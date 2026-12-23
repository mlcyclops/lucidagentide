// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/leftover_reaper.ts` (P-RECOVER.1, ADR-0385; P-RECOVER.5, ADR-0848): stop what the
//! engine PROVABLY left behind, and say what else may be its own.
//!
//! # What is stopped
//!
//! 1. The engine: this run's by its own child handle ([`current_engine_targets`]), an earlier one when
//!    its pid, image path (case-insensitive on win32) and start time (within 5s) match the run ledger
//!    ([`plan_leftovers`]).
//! 2. What hangs from a live engine by parent pid, when no process on the way started before its parent,
//!    after the listing, or at an unknown time. On Windows the job of a running engine must hold the
//!    process too (`lucid_shell::engine::supervisor`).
//!
//! That includes a program the engine opened for the user, as long as the engine is its parent. Never
//! stopped: this process and what it started besides the engine, pids 0-4, held lanes ([`held_lanes`]),
//! anything picked by name.
//!
//! # What is only reported (`unproven`)
//!
//! - The other descendants of a live engine.
//! - Processes that name the pid of an engine that is gone as their parent.
//! - Members of the engine's process group or job object ([`crate::owned_child`]) and helpers that were
//!   written down while it ran ([`ChildRecord`]). Neither is ever a reason to stop a process.
//!
//! # How a stop goes
//!
//! Every signal goes to one process, and only when it still is the one that was listed: a fresh listing
//! shows the same start time (Linux, macOS), and the system confirms it right before the signal, by a
//! pidfd and clock ticks since boot on Linux, by the creation time through the handle on Windows, by the
//! start time on macOS. SIGKILL goes only to a process that got SIGTERM. A target counts as stopped
//! when two complete listings in a row do not show its pid. A listing is complete when it holds this
//! very process and every entry of it could be read.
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
#[cfg(not(windows))]
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::Value;

#[cfg(not(windows))]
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
    /// Its program file is a lane holder's (`native/lucid-holder`).
    pub holder: bool,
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
            .field("holder", &self.holder)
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
    /// Proven ours, so safe to stop: the engine first, then descendants in walk order.
    pub targets: Vec<LeftoverTarget>,
    /// May be ours, each with its reason: reported and left running.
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
        // `lucid-engine-rs` is the program in front of the TypeScript engine (the crate `lucid-engine`).
        "lucid-engine" | "lucid-engine-rs" => "engine",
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
    walk(rows, root, platform, &HashSet::new(), f64::INFINITY).0
}

/// What hangs from `root` by parent pid, breadth first, without the processes in `skip` and what only
/// hangs from those: first the proven ones, then those with a start time on the way that is unknown or
/// lies after the listing.
fn walk<'a>(
    rows: &'a [ProcRow],
    root: &ProcRow,
    platform: &str,
    skip: &HashSet<u32>,
    listed_at: f64,
) -> (Vec<&'a ProcRow>, Vec<&'a ProcRow>) {
    let (mut proven, mut unsure) = (Vec::new(), Vec::new());
    let mut seen = HashSet::from([root.pid]);
    let mut queue = VecDeque::from([(root.pid, root.started_at, true)]);
    while let Some((parent, parent_start, parent_proven)) = queue.pop_front() {
        for r in rows {
            if r.ppid != parent || seen.contains(&r.pid) || skip.contains(&r.pid) {
                continue;
            }
            let is_proven = match (parent_start, r.started_at) {
                (Some(p), Some(s)) if !not_before(platform, s, p) => continue,
                (Some(_), Some(s)) => parent_proven && s <= listed_at + START_TOLERANCE_MS,
                _ => false,
            };
            seen.insert(r.pid);
            let list = if is_proven { &mut proven } else { &mut unsure };
            list.push(r);
            queue.push_back((r.pid, r.started_at, is_proven));
        }
    }
    (proven, unsure)
}

/// Whether a program file is a lane holder's.
fn is_holder(file: &str) -> bool {
    let name = file.rsplit(['\\', '/']).next().unwrap_or(file);
    // Linux says so when the file was replaced under the running program.
    let name = name.strip_suffix(" (deleted)").unwrap_or(name);
    name.eq_ignore_ascii_case("lucid-holder") || name.eq_ignore_ascii_case("lucid-holder.exe")
}

/// The holders of held lanes and all that runs under them. A holder keeps its lane's agent working while
/// no engine is there, and ends both by itself.
pub fn held_lanes(rows: &[ProcRow]) -> HashSet<u32> {
    let mut out = HashSet::new();
    for holder in rows.iter().filter(|r| r.holder) {
        out.insert(holder.pid);
        out.extend(strict_descendants(rows, holder, "").iter().map(|r| r.pid));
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

/// The recorded helpers that may still run: same pid and name, and no other start time.
pub fn recorded_alive(
    rows: &[ProcRow],
    children: &[ChildRecord],
    self_pid: u32,
) -> Vec<LeftoverTarget> {
    let skip = never_ours(rows, self_pid);
    let recorded = |r: &&ProcRow| {
        children.iter().any(|c| {
            let times = c.started_at.zip(r.started_at);
            c.pid == r.pid
                && c.name == r.name
                && times.is_none_or(|(a, b)| (a - b).abs() <= START_TOLERANCE_MS)
        })
    };
    rows.iter()
        .filter(|r| r.pid > 4 && !skip.contains(&r.pid))
        .filter(recorded)
        .map(|r| {
            target(
                r,
                "was recorded as a helper of an earlier engine".to_owned(),
            )
        })
        .collect()
}

/// This process, all it started, and held lanes.
fn never_ours(rows: &[ProcRow], self_pid: u32) -> HashSet<u32> {
    let mut out = loose_subtree(rows, self_pid);
    out.extend(held_lanes(rows));
    out
}

fn target(r: &ProcRow, why: String) -> LeftoverTarget {
    LeftoverTarget {
        row: r.clone(),
        role: role_of(&r.name),
        why,
    }
}

/// The plan for a live `engine` that is ours, leaving out the processes in `skip`.
fn live_plan(
    rows: &[ProcRow],
    engine: &ProcRow,
    why: &str,
    platform: &str,
    skip: &HashSet<u32>,
    listed_at: f64,
) -> LeftoverPlan {
    let (proven, unsure) = walk(rows, engine, platform, skip, listed_at);
    let named = |list: Vec<&ProcRow>, note: &str| -> Vec<LeftoverTarget> {
        let why = format!("descendant of pid {}{note}", engine.pid);
        let list = list.into_iter().filter(|r| r.pid > 4);
        list.map(|r| target(r, why.clone())).collect()
    };
    let mut targets = named(proven, "");
    if engine.pid > 4 && !skip.contains(&engine.pid) {
        let role = "engine";
        targets.insert(
            0,
            LeftoverTarget {
                role,
                ..target(engine, why.to_owned())
            },
        );
    }
    LeftoverPlan {
        engine_verdict: EngineVerdict::AliveOurs,
        targets,
        unproven: named(
            unsure,
            " whose start time is unknown or lies after the process listing",
        ),
    }
}

/// Decides which live processes the previous run provably left behind (see the module docs).
/// `rows` is one enumeration of the whole process table, taken at `listed_at` (epoch ms); `prev` the
/// previous ledger's engine record. `tolerance_ms` defaults to [`START_TOLERANCE_MS`].
pub fn plan_leftovers(
    rows: &[ProcRow],
    prev: Option<&EngineRecord>,
    self_pid: u32,
    platform: &str,
    tolerance_ms: Option<f64>,
    listed_at: f64,
) -> LeftoverPlan {
    let nothing = |engine_verdict| LeftoverPlan {
        engine_verdict,
        targets: Vec::new(),
        unproven: Vec::new(),
    };
    let Some(prev) = prev else {
        return nothing(EngineVerdict::NoRecord);
    };
    let tolerance = tolerance_ms.unwrap_or(START_TOLERANCE_MS);
    let is_prev = |pid: u32| u64::from(pid) == prev.pid;
    let skip = never_ours(rows, self_pid);
    let holder = rows.iter().find(|r| is_prev(r.pid));
    if let Some(engine) = holder
        && same_image(platform, engine, &prev.exe)
        && let Some(started) = engine.started_at
        && (started - prev.started_at).abs() <= tolerance
    {
        let why = "the previous run's engine (pid, image path and start time match the run ledger)";
        return live_plan(rows, engine, why, platform, &skip, listed_at);
    }
    // A parent pid is no proof once the parent is gone. What started before the engine was never its
    // child, and what started after the program that has its pid now is that program's.
    let holder_start = holder.and_then(|h| h.started_at);
    let orphan = |r: &&ProcRow| {
        is_prev(r.ppid)
            && !is_prev(r.pid)
            && r.pid > 4
            && !skip.contains(&r.pid)
            && r.started_at.is_none_or(|s| {
                not_before(platform, s, prev.started_at) && holder_start.is_none_or(|h| s < h)
            })
    };
    let why = format!(
        "names pid {}, an engine that is no longer running, as its parent",
        prev.pid
    );
    LeftoverPlan {
        unproven: rows
            .iter()
            .filter(orphan)
            .map(|r| target(r, why.clone()))
            .collect(),
        ..nothing(holder.map_or(EngineVerdict::Gone, |_| EngineVerdict::PidReused))
    }
}

/// What stopping this run's engine may select, from one listing taken at `listed_at`. `running` is the
/// engine's pid when its handle says, AFTER the listing, that it still runs: only then is the row with
/// that pid the engine. Otherwise the ledger rules of [`plan_leftovers`] apply. `false` when the listing
/// cannot show all that the engine had started: it has exited, is not listed, or its start is unknown.
pub fn current_engine_targets(
    rows: &[ProcRow],
    running: Option<u32>,
    ledger: Option<&EngineRecord>,
    self_pid: u32,
    platform: &str,
    listed_at: f64,
) -> (LeftoverPlan, bool) {
    let Some(engine) = rows.iter().find(|r| Some(r.pid) == running) else {
        let ledger = ledger.filter(|_| running.is_none());
        let plan = plan_leftovers(rows, ledger, self_pid, platform, None, listed_at);
        return (plan, false);
    };
    let mut skip = held_lanes(rows);
    skip.insert(self_pid);
    let why = "this run's engine (its own child handle)";
    let mut plan = live_plan(rows, engine, why, platform, &skip, listed_at);
    let walked = engine.started_at.is_some();
    if !walked {
        plan.targets.clear();
    }
    (plan, walked)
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
            "$ErrorActionPreference = 'Stop'; \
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
        let (token, tail) = rest.split_at(rest.find(is_js_space).unwrap_or(rest.len()));
        rest = tail.trim_start_matches(is_js_space);
        token
    };
    let (pid, parent, _weekday, month) = (token(), token(), token(), token());
    let (day, time, year) = (token(), token(), token());
    // The TS regex `(.*)$`: `.` stops at a line terminator, so one anywhere drops the row.
    if rest.contains(['\n', '\r', '\u{2028}', '\u{2029}']) || year.len() != 4 {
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
        holder: false,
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
    let exe = string("x").filter(|x| !x.is_empty());
    Some(ProcRow {
        pid: whole_pid(number("p")?)?,
        ppid: whole_pid(number("pp")?)?,
        name: string("n").unwrap_or("").to_owned(),
        exe: exe.map(str::to_owned),
        command: None,
        started_at: number("c").filter(|c| c.is_finite() && *c > 0.0),
        start_ticks: None,
        holder: exe.is_some_and(is_holder),
        cpu_ms: number("t").filter(|t| t.is_finite() && *t >= 0.0),
        io_bytes: number("b").filter(|b| b.is_finite() && *b >= 0.0),
    })
}

/// The entries of a query's output, `None` for each that cannot be read. `None` when it is not JSON.
fn read_entries(platform: &str, stdout: &str) -> Option<Vec<Option<ProcRow>>> {
    let text = js_trim(stdout);
    if text.is_empty() {
        return Some(Vec::new());
    }
    if platform != "win32" {
        let lines = text.split('\n').filter(|line| !js_trim(line).is_empty());
        return Some(lines.map(parse_ps_line).collect());
    }
    Some(match crate::json::parse(text).ok()? {
        Value::Array(items) => items.iter().map(parse_win_row).collect(),
        item => vec![parse_win_row(&item)],
    })
}

/// Parses the query's output and leaves out what cannot be read; see [`read_process_list`].
pub fn parse_process_list(platform: &str, stdout: &str) -> Vec<ProcRow> {
    let entries = read_entries(platform, stdout).unwrap_or_default();
    entries.into_iter().flatten().collect()
}

/// The rows of a finished query (`code` is its exit status), as `checkProcessList` accepts them.
/// `self_pid` is this process, which a listing of the whole table must show.
///
/// # Errors
///
/// The query failed, an entry of its answer or a POSIX start time could not be read, or the whole table
/// came without this process. A caller must never read that as "nothing is running".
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
    let entries = read_entries(platform, stdout).unwrap_or_else(|| vec![None]);
    let rows: Option<Vec<ProcRow>> = entries.into_iter().collect();
    let rows = rows
        .filter(|rows| platform == "win32" || rows.iter().all(|r| r.started_at.is_some()))
        .ok_or_else(|| io::Error::other("an entry of the process list could not be read"))?;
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
#[cfg(not(windows))]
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

/// The real process table: `ps` and signals, or on Windows its own table and `TerminateProcess`.
#[derive(Debug, Clone)]
pub struct SystemProcesses {
    #[cfg(not(windows))]
    platform: String,
    started: Instant,
}

impl SystemProcesses {
    /// This machine's table, for a `process.platform` string.
    #[cfg_attr(
        windows,
        expect(
            unused_variables,
            clippy::needless_pass_by_value,
            reason = "Windows has one way to list"
        )
    )]
    pub fn new(platform: impl Into<String>) -> Self {
        Self {
            #[cfg(not(windows))]
            platform: platform.into(),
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

/// Adds what `ps` does not say, and drops processes that ended since it ran, zombies included.
#[cfg(target_os = "linux")]
fn add_proc_facts(rows: &mut Vec<ProcRow>) {
    rows.retain_mut(|r| {
        let proc = |what: &str| format!("/proc/{}/{what}", r.pid);
        let ticks = match proc_stat(r.pid) {
            // A process whose first thread has ended shows as a zombie while others still run.
            Ok((b'Z', _)) if std::fs::read_dir(proc("task")).map_or(0, Iterator::count) < 2 => {
                return false;
            }
            Ok((b'X', _)) => return false,
            Ok((_, ticks)) => Some(ticks),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return false,
            Err(e) if e.raw_os_error() == Some(libc::ESRCH) => return false,
            Err(_) => None,
        };
        r.start_ticks = ticks;
        r.holder = std::fs::read_link(proc("exe")).is_ok_and(|f| is_holder(&f.to_string_lossy()));
        true
    });
}

/// Adds what `ps` does not say.
#[cfg(target_os = "macos")]
fn add_proc_facts(rows: &mut Vec<ProcRow>) {
    let mut path = [0_u8; 4096];
    for r in rows {
        let Ok(pid) = i32::try_from(r.pid) else {
            continue;
        };
        // SAFETY: `path` is writable for the 4096 bytes given, the most this call takes.
        let len = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), 4096) };
        let file = usize::try_from(len).ok().and_then(|len| path.get(..len));
        r.holder = file.is_some_and(|f| is_holder(&String::from_utf8_lossy(f)));
    }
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
        // No pidfd to be had: by the pid just compared.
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
    /// From the system's own table. It answers at once, so `limit` has nothing to end.
    #[cfg(windows)]
    fn list(&mut self, pid: Option<NonZeroU32>, _limit: Duration) -> io::Result<Vec<ProcRow>> {
        let rows = crate::windows_processes::list(pid.map(NonZeroU32::get))?;
        let row = |p: crate::windows_processes::Process| ProcRow {
            pid: p.pid,
            ppid: p.parent,
            holder: p.exe.as_deref().is_some_and(is_holder),
            name: p.name,
            exe: p.exe,
            command: None,
            started_at: p.started_at,
            start_ticks: None,
            cpu_ms: p.cpu_ms,
            io_bytes: p.io_bytes,
        };
        let rows: Vec<ProcRow> = rows.into_iter().map(row).collect();
        if pid.is_none() && !rows.iter().any(|r| r.pid == std::process::id()) {
            return Err(io::Error::other(
                "the process list is incomplete: this process is missing",
            ));
        }
        Ok(rows)
    }

    #[cfg(not(windows))]
    fn list(&mut self, pid: Option<NonZeroU32>, limit: Duration) -> io::Result<Vec<ProcRow>> {
        let spec = process_list_spec(&self.platform, pid, &HashMap::new());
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
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let rows = rows.map(|mut rows| {
            add_proc_facts(&mut rows);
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

/// Whether `now`, a later row of the same pid as `was`, may be the same process: only for keeping it on
/// a list of what is reported, never for a signal. Clock ticks since boot decide when both rows have
/// them; otherwise another start time and another program make another process.
pub fn may_be_same(was: &ProcRow, now: &ProcRow) -> bool {
    if let (Some(a), Some(b)) = (was.start_ticks, now.start_ticks) {
        return a == b;
    }
    let known = was.started_at.is_some() && now.started_at.is_some();
    let moved = known && was.started_at != now.started_at;
    !moved || (&was.name, &was.exe, &was.command) == (&now.name, &now.exe, &now.command)
}

/// The fate of one stop target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum StopFate {
    /// Two complete listings in a row did not show its pid.
    Stopped,
    /// Still there, never signalled, or not observable.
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

/// What the last listing said about a stop target.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    /// The listing failed.
    Unknown,
    /// The same pid and start time.
    Same,
    /// The pid is not there; the next listing confirms that or not.
    Gone,
    /// The pid shows another start time: not ours to signal, and not seen to stop. This stays.
    Moved,
}

/// Takes one listing and drops from `left` what two in a row showed gone.
fn look_again(ops: &mut impl ProcessOps, left: &mut Vec<(&ProcRow, Look)>, end: Duration) {
    let rows = list_until(ops, None, end).ok();
    left.retain_mut(|(target, look)| {
        let now = rows.as_ref().map_or(Look::Unknown, |rows| {
            match rows.iter().find(|r| r.pid == target.pid) {
                None => Look::Gone,
                Some(r) if r.started_at == target.started_at => Look::Same,
                Some(_) => Look::Moved,
            }
        });
        if *look == Look::Moved {
            return true;
        }
        let confirmed = *look == Look::Gone && now == Look::Gone;
        *look = now;
        !confirmed
    });
}

/// Stops exactly `targets` and returns each pid's fate, in target order. win32: ends each at once.
/// POSIX: SIGTERM to those a fresh listing still shows, up to `grace` (default 3s) for them to go, then
/// SIGKILL to those of them the last listing still shows: never to one that got no SIGTERM. A target
/// with an unknown start time is never signalled. Over by `end` ([`ProcessOps::now`]'s clock), give or
/// take 300ms.
pub fn stop_processes(
    ops: &mut impl ProcessOps,
    targets: &[ProcRow],
    platform: &str,
    grace: Option<Duration>,
    end: Duration,
) -> Vec<(u32, StopFate)> {
    let known = targets.iter().filter(|t| t.started_at.is_some());
    let mut left: Vec<(&ProcRow, Look)> = known.map(|t| (t, Look::Same)).collect();
    if !left.is_empty() {
        stop_all(ops, &mut left, platform, grace, end);
    }
    let fate = |t: &ProcRow| {
        if t.started_at.is_none() || left.iter().any(|(l, _)| l.pid == t.pid) {
            StopFate::StopFailed
        } else {
            StopFate::Stopped
        }
    };
    targets.iter().map(|t| (t.pid, fate(t))).collect()
}

/// Leaves in `left` what was not seen to stop.
fn stop_all(
    ops: &mut impl ProcessOps,
    left: &mut Vec<(&ProcRow, Look)>,
    platform: &str,
    grace: Option<Duration>,
    end: Duration,
) {
    let windows = platform == "win32";
    // The pids that were asked to end: only they may be killed.
    let mut asked = Vec::new();
    if windows {
        for (t, _) in left.iter() {
            ops.signal(t, Signal::Kill);
        }
    } else {
        look_again(ops, left, end);
        if left.iter().any(|(_, look)| *look == Look::Unknown) {
            return;
        }
        for (t, _) in left.iter().filter(|(_, look)| *look == Look::Same) {
            ops.signal(t, Signal::Term);
            asked.push(t.pid);
        }
    }
    look_again(ops, left, end);
    let deadline = (ops.now() + grace.unwrap_or(Duration::from_secs(3))).min(end);
    while left.iter().any(|(_, look)| *look != Look::Moved) && ops.now() < deadline {
        // Nothing to wait for when all that is missing is the second look.
        if left
            .iter()
            .any(|(_, l)| matches!(l, Look::Same | Look::Unknown))
        {
            ops.pause(Duration::from_millis(250));
        }
        look_again(ops, left, end);
    }
    // `asked` is empty on win32.
    let ignored = |(t, look): &&(&ProcRow, Look)| *look == Look::Same && asked.contains(&t.pid);
    if left.iter().any(|l| ignored(&l)) {
        for (t, _) in left.iter().filter(ignored) {
            ops.signal(t, Signal::Kill);
        }
        ops.pause(Duration::from_millis(300));
        look_again(ops, left, end);
    }
    if left.iter().any(|(_, look)| *look == Look::Gone) {
        look_again(ops, left, end);
    }
}

#[cfg(test)]
mod tests {
    use super::{role_of, signalable};

    #[test]
    fn the_program_in_front_of_the_engine_is_an_engine_too() {
        assert_eq!(role_of("lucid-engine-rs"), "engine");
        assert_eq!(role_of("lucid-engine-rs.exe"), "engine");
        assert_eq!(role_of("lucid-engine-rs2"), "helper");
    }

    #[test]
    fn system_pids_groups_and_this_process_are_never_signalled() {
        for pid in [0, 1, 4, std::process::id(), 1 << 31, u32::MAX] {
            assert_eq!(signalable(pid), None, "{pid}");
        }
        assert_eq!(signalable(5), Some(5));
    }
}
