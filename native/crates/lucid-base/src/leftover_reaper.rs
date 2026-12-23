// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/leftover_reaper.ts` (P-RECOVER.1, ADR-0385): stop what the previous run
//! PROVABLY left behind.
//!
//! 1. The previous engine is ours only if its recorded pid is alive, that process's image path equals
//!    the recorded exe (case-insensitive on win32) and its creation time is within 5s of the recorded
//!    start.
//! 2. The engine's descendants are ours, walked by parent pid with a creation-order check on every
//!    edge: Windows never clears a parent pid, so a recycled one can only "look like" a child.
//! 3. When a stranger holds the dead engine's pid, processes still naming that pid that were created
//!    after the engine's recorded start and before the stranger are its orphans, plus their
//!    descendants. When nobody holds the pid, such processes are only `unproven`: Windows keeps the
//!    parent pid of a program that has exited, so the pid may have been somebody else's since.
//! 4. Never the current process or its descendants, never pids 0-4, never anything picked by name.
//!
//! Every selected pid is named explicitly. win32 runs one `taskkill /F` without `/T`, which would
//! walk parent pids with no creation-order check. POSIX sends SIGTERM, waits, then SIGKILLs the
//! survivors that a fresh listing shows with the same pid and creation time. All calls here block.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::hash::BuildHasher;
use std::io;
use std::num::NonZeroU32;
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::child::run_bounded;
use crate::exe_path::{powershell_exe, system32_exe};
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
    /// May be ours, in the same order: orphans of an engine whose pid nobody holds any more, and what
    /// they started. Never stop one without asking the user.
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
    let mut out = Vec::new();
    let mut seen = HashSet::from([root.pid]);
    let mut queue = VecDeque::from([(root.pid, root.started_at)]);
    while let Some((parent, started)) = queue.pop_front() {
        let Some(parent_start) = started else {
            continue;
        };
        for r in rows {
            let child_of_parent = r.ppid == parent
                && !seen.contains(&r.pid)
                && r.started_at
                    .is_some_and(|s| not_before(platform, s, parent_start));
            if child_of_parent {
                seen.insert(r.pid);
                out.push(r);
                queue.push_back((r.pid, r.started_at));
            }
        }
    }
    out
}

/// The targets picked so far, in walk order.
struct Picker<'a> {
    rows: &'a [ProcRow],
    platform: &'a str,
    excluded: HashSet<u32>,
    seen: HashSet<u32>,
    targets: Vec<LeftoverTarget>,
}

impl Picker<'_> {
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

    fn add_tree(&mut self, root: &ProcRow, why: String, role: Option<&'static str>) {
        self.add(root, why, role);
        for d in strict_descendants(self.rows, root, self.platform) {
            self.add(d, format!("descendant of pid {}", root.pid), None);
        }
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
    let mut picker = Picker {
        rows,
        platform,
        excluded: loose_subtree(rows, self_pid),
        seen: HashSet::new(),
        targets: Vec::new(),
    };
    if let Some(engine) = ours {
        picker.add_tree(
            engine,
            "the previous run's engine (pid, image path and start time match the run ledger)"
                .to_owned(),
            Some("engine"),
        );
    } else if let Some(ceiling) = holder.map_or(Some(f64::INFINITY), |h| h.started_at) {
        // Orphans of the dead engine: still naming its pid as parent, created after it started, and
        // (when a stranger now holds that pid) before the stranger, whose children the later ones are.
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
    let (targets, unproven) = if engine_verdict == EngineVerdict::Gone {
        (Vec::new(), picker.targets)
    } else {
        (picker.targets, Vec::new())
    };
    LeftoverPlan {
        engine_verdict,
        targets,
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

/// The rows of a finished query (`code` is its exit status).
///
/// # Errors
///
/// The query failed, or answered with something that names no process when at least one must exist.
/// A caller must never read that as "nothing is running".
pub fn read_process_list(
    platform: &str,
    pid: Option<NonZeroU32>,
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
    let rows = parse_process_list(platform, stdout);
    if rows.is_empty() && (pid.is_none() || !js_trim(stdout).is_empty()) {
        return Err(io::Error::other("process query output names no process"));
    }
    Ok(rows)
}

// ── Stopping ───────────────────────────────────────────────────────────────────────────────────

/// The win32 kill: every proven pid named, no `/T`.
pub fn taskkill_args(pids: &[u32]) -> Vec<String> {
    let mut args = vec!["/F".to_owned()];
    for pid in pids {
        args.extend(["/PID".to_owned(), pid.to_string()]);
    }
    args
}

/// A POSIX signal the reaper sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the two signals the reaper sends")]
pub enum Signal {
    /// SIGTERM.
    Term,
    /// SIGKILL.
    Kill,
}

/// The OS side of enumeration and stopping, and its clock.
pub trait ProcessOps {
    /// The whole table, or one pid.
    ///
    /// # Errors
    ///
    /// The query failed: "could not look", unlike "nothing is running".
    fn list(&mut self, pid: Option<NonZeroU32>) -> io::Result<Vec<ProcRow>>;
    /// Sends `signal` to one process (POSIX). A failure shows up as a survivor.
    fn signal(&mut self, pid: u32, signal: Signal);
    /// One `taskkill` naming `pids` (win32). A failure shows up as a survivor.
    fn taskkill(&mut self, pids: &[u32]);
    /// Waits `d`.
    fn pause(&mut self, d: Duration);
    /// Monotonic time since some fixed moment.
    fn now(&mut self) -> Duration;
}

/// The real process table: `ps` and `kill`, or PowerShell and `taskkill`.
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

/// Longest a query or `taskkill` may take, and the most it may print.
const QUERY_TIMEOUT: Duration = Duration::from_secs(15);
const QUERY_MAX_BYTES: u64 = 16 * 1024 * 1024;

impl ProcessOps for SystemProcesses {
    fn list(&mut self, pid: Option<NonZeroU32>) -> io::Result<Vec<ProcRow>> {
        let spec = process_list_spec(&self.platform, pid, &self.env);
        let mut command = Command::new(&spec.cmd);
        command.args(&spec.args).envs(spec.env.iter().copied());
        let out = run_bounded(command, QUERY_TIMEOUT, QUERY_MAX_BYTES)?;
        read_process_list(
            &self.platform,
            pid,
            out.code,
            &String::from_utf8_lossy(&out.stdout),
        )
    }

    fn signal(&mut self, pid: u32, signal: Signal) {
        #[cfg(unix)]
        if let Some(pid) = signalable(pid) {
            let signal = match signal {
                Signal::Term => libc::SIGTERM,
                Signal::Kill => libc::SIGKILL,
            };
            // SAFETY: kill takes no pointers, and `pid` is positive, so it names one process.
            unsafe { libc::kill(pid, signal) };
        }
        #[cfg(not(unix))]
        let _ = (pid, signal);
    }

    fn taskkill(&mut self, pids: &[u32]) {
        let pids: Vec<u32> = pids
            .iter()
            .copied()
            .filter(|&p| signalable(p).is_some())
            .collect();
        if pids.is_empty() {
            return;
        }
        let mut command = Command::new(system32_exe("taskkill.exe", &self.env));
        command.args(taskkill_args(&pids));
        // taskkill exits non-zero when any pid was already gone; the survivor check is the truth.
        let _ = run_bounded(command, QUERY_TIMEOUT, QUERY_MAX_BYTES);
    }

    fn pause(&mut self, d: Duration) {
        std::thread::sleep(d);
    }

    fn now(&mut self) -> Duration {
        self.started.elapsed()
    }
}

/// The fate of one stop target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum StopFate {
    /// Observed gone, by pid and creation time.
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

/// A stop target the last listing did not show to be gone.
struct Survivor<'a> {
    target: &'a ProcRow,
    /// The listing showed this very process: same pid, same known creation time.
    proven: bool,
}

/// Which of `targets` may still be alive. A listing that failed, or an unknown creation time on
/// either side, proves neither that a target is gone nor that its pid is still the same process.
fn survivors<'a>(
    ops: &mut impl ProcessOps,
    targets: impl Iterator<Item = &'a ProcRow>,
) -> Vec<Survivor<'a>> {
    let Ok(now) = ops.list(None) else {
        return targets
            .map(|target| Survivor {
                target,
                proven: false,
            })
            .collect();
    };
    targets
        .filter_map(|target| {
            let row = now.iter().find(|r| r.pid == target.pid)?;
            let known = row.started_at.is_some() && target.started_at.is_some();
            let equal = row.started_at == target.started_at;
            (equal || !known).then_some(Survivor {
                target,
                proven: known && equal,
            })
        })
        .collect()
}

/// Stops exactly `targets` and returns each pid's fate, in target order. win32: one `taskkill /F`.
/// POSIX: SIGTERM, up to `grace` (default 3s) for them to go, then SIGKILL for those that a listing
/// still shows as the same process.
pub fn stop_processes(
    ops: &mut impl ProcessOps,
    targets: &[ProcRow],
    platform: &str,
    grace: Option<Duration>,
) -> Vec<(u32, StopFate)> {
    if targets.is_empty() {
        return Vec::new();
    }
    let windows = platform == "win32";
    if windows {
        ops.taskkill(&targets.iter().map(|t| t.pid).collect::<Vec<_>>());
    } else {
        for t in targets {
            ops.signal(t.pid, Signal::Term);
        }
    }
    let mut left = survivors(ops, targets.iter());
    let deadline = ops.now() + grace.unwrap_or(Duration::from_secs(3));
    while !left.is_empty() && ops.now() < deadline {
        ops.pause(Duration::from_millis(250));
        left = survivors(ops, left.iter().map(|s| s.target));
    }
    if !windows && left.iter().any(|s| s.proven) {
        for s in left.iter().filter(|s| s.proven) {
            ops.signal(s.target.pid, Signal::Kill);
        }
        ops.pause(Duration::from_millis(300));
        left = survivors(ops, left.iter().map(|s| s.target));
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
