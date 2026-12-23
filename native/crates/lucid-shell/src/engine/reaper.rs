// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/leftover_reaper.ts` (P-RECOVER.1, ADR-0385): stop what the previous run PROVABLY
//! left behind. Ownership is proven by the run ledger's engine record (pid + image + start time
//! within 5s), descendants by parent pid with a creation-order check on every edge, and orphans of a
//! dead engine by its pid and start time. Never this process's tree, never pids 0-4, never by name.

#![expect(
    clippy::float_cmp,
    reason = "pids and ports are JS numbers compared exactly, as the TypeScript `===` does"
)]

use std::collections::HashSet;
use std::io;
use std::num::NonZeroU32;
use std::time::Duration;

use serde_json::Value;

use super::port_guard::{all_digits, base_name, dot_tail, token};
use super::{CommandSpec, js, powershell_exe, run_with_timeout, system32_exe};

/// One process-table row (`leftover_reaper.ts:40`). Pids are JS numbers (the Windows parse accepts any
/// JSON number), so they stay `f64`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcRow {
    /// Process id.
    pub pid: f64,
    /// Parent process id.
    pub ppid: f64,
    /// Image name.
    pub name: String,
    /// Full image path (Windows `ExecutablePath`).
    pub exe: Option<String>,
    /// Full command line (POSIX `args`).
    pub command: Option<String>,
    /// Creation time, epoch ms (POSIX: second resolution).
    pub started_at: Option<f64>,
    /// Cumulative CPU ms (Windows only).
    pub cpu_ms: Option<f64>,
    /// Cumulative I/O bytes (Windows only).
    pub io_bytes: Option<f64>,
}

/// The engine a run spawned, as the run ledger records it (`run_ledger.ts:30`).
#[derive(Debug, Clone, PartialEq)]
pub struct EngineRecord {
    /// Engine pid.
    pub pid: u32,
    /// OS creation time (epoch ms), else the spawn time.
    pub started_at: f64,
    /// Windows: the OS image path; POSIX: the spawned command.
    pub exe: String,
}

/// What became of the previous run's engine (`leftover_reaper.ts:58`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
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
    /// The TypeScript string form.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoRecord => "no-record",
            Self::AliveOurs => "alive-ours",
            Self::Gone => "gone",
            Self::PidReused => "pid-reused",
        }
    }
}

/// A process proven to be the previous run's (`leftover_reaper.ts:60`).
#[derive(Debug, Clone, PartialEq)]
pub struct LeftoverTarget {
    /// The process.
    pub row: ProcRow,
    /// What LUCID used it for.
    pub role: String,
    /// Why it is provably ours.
    pub why: String,
}

/// The reaper's decision (`leftover_reaper.ts:66`).
#[derive(Debug, Clone, PartialEq)]
pub struct LeftoverPlan {
    /// The previous engine's fate.
    pub engine_verdict: EngineVerdict,
    /// Roots first, then descendants in walk order.
    pub targets: Vec<LeftoverTarget>,
}

/// Start-time tolerance of the ownership proof.
pub const START_TOLERANCE_MS: f64 = 5000.0;

/// `roleOf` (`leftover_reaper.ts:75`): what LUCID used a process for, from its image name.
pub fn role_of(name: &str) -> &'static str {
    let lower = name.to_lowercase();
    let n = lower.strip_suffix(".exe").unwrap_or(&lower);
    // `lucid-engine-rs` is the program in front of the TypeScript engine (the crate `lucid-engine`).
    if n == "lucid-engine" || n == "lucid-engine-rs" {
        return "engine";
    }
    if n == "omp" || n == "bun" {
        return "agent (omp)";
    }
    if n.starts_with("whisper-server") {
        return "speech (whisper)";
    }
    if n.starts_with("headroom") {
        return "context proxy (headroom)";
    }
    // /^python(?:w|3(?:\.\d+)?)?$/
    let scanner = match n.strip_prefix("python") {
        Some("" | "w" | "3") => true,
        Some(rest) => rest.strip_prefix("3.").is_some_and(all_digits),
        None => false,
    };
    if scanner { "scanner" } else { "helper" }
}

fn same_image(platform: &str, row: &ProcRow, exe: &str) -> bool {
    if platform == "win32" {
        let norm = |p: &str| p.replace('/', "\\").to_lowercase();
        return row.exe.as_deref().is_some_and(|x| norm(x) == norm(exe));
    }
    if let Some(x) = row.exe.as_deref().filter(|x| !x.is_empty()) {
        return x == exe;
    }
    row.command
        .as_deref()
        .is_some_and(|c| c == exe || c.strip_prefix(exe).is_some_and(|r| r.starts_with(' ')))
}

/// Child created no earlier than parent; POSIX compares whole seconds.
fn not_before(platform: &str, child: f64, parent: f64) -> bool {
    if platform == "win32" {
        child >= parent
    } else {
        (child / 1000.0).floor() >= (parent / 1000.0).floor()
    }
}

/// Pid sets key on the `f64` bits: pids are whole JS numbers, never `-0` or `NaN`, so bit equality is `===`.
/// Every pid reachable from `root` by parent pid, no creation-order filter (exclusion only).
fn loose_subtree(rows: &[ProcRow], root: f64) -> HashSet<u64> {
    let mut out = HashSet::from([root.to_bits()]);
    let mut grew = true;
    while grew {
        grew = false;
        for r in rows {
            if !out.contains(&r.pid.to_bits()) && out.contains(&r.ppid.to_bits()) && r.pid != r.ppid
            {
                out.insert(r.pid.to_bits());
                grew = true;
            }
        }
    }
    out
}

/// `strictDescendants` (`leftover_reaper.ts:111`): descendants of `root` whose every edge passes the
/// creation-order check, breadth first; `root` excluded.
pub fn strict_descendants<'a>(
    rows: &'a [ProcRow],
    root: &ProcRow,
    platform: &str,
) -> Vec<&'a ProcRow> {
    let mut out: Vec<&ProcRow> = Vec::new();
    let mut seen = HashSet::from([root.pid.to_bits()]);
    let mut queue: std::collections::VecDeque<(f64, Option<f64>)> =
        std::collections::VecDeque::from([(root.pid, root.started_at)]);
    while let Some((pid, started)) = queue.pop_front() {
        let Some(parent_start) = started else {
            continue;
        };
        for r in rows {
            if r.ppid != pid || seen.contains(&r.pid.to_bits()) {
                continue;
            }
            let Some(s) = r.started_at else { continue };
            if !not_before(platform, s, parent_start) {
                continue;
            }
            seen.insert(r.pid.to_bits());
            out.push(r);
            queue.push_back((r.pid, r.started_at));
        }
    }
    out
}

/// `planLeftovers` (`leftover_reaper.ts:133`). `tolerance_ms` defaults to [`START_TOLERANCE_MS`].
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
        };
    };
    let tol = tolerance_ms.unwrap_or(START_TOLERANCE_MS);
    let prev_pid = f64::from(prev.pid);
    let excluded = loose_subtree(rows, f64::from(self_pid));
    let holder = rows.iter().find(|r| r.pid == prev_pid);
    let engine_ours = holder.is_some_and(|h| {
        h.started_at.is_some_and(|s| {
            same_image(platform, h, &prev.exe) && (s - prev.started_at).abs() <= tol
        })
    });
    let engine_verdict = match (engine_ours, holder) {
        (true, _) => EngineVerdict::AliveOurs,
        (false, Some(_)) => EngineVerdict::PidReused,
        (false, None) => EngineVerdict::Gone,
    };

    let mut picked: Vec<LeftoverTarget> = Vec::new();
    let mut picked_pids: HashSet<u64> = HashSet::new();
    let mut add = |r: &ProcRow, why: String, is_engine: bool| {
        if r.pid <= 4.0
            || excluded.contains(&r.pid.to_bits())
            || !picked_pids.insert(r.pid.to_bits())
        {
            return;
        }
        let role = if is_engine {
            "engine"
        } else {
            role_of(&r.name)
        };
        picked.push(LeftoverTarget {
            row: r.clone(),
            role: role.to_owned(),
            why,
        });
    };
    let mut add_tree = |root: &ProcRow, why: String, is_engine: bool| {
        add(root, why, is_engine);
        for d in strict_descendants(rows, root, platform) {
            add(
                d,
                format!("descendant of pid {}", js::fmt_num(root.pid)),
                false,
            );
        }
    };

    if let (true, Some(h)) = (engine_ours, holder) {
        add_tree(
            h,
            "the previous run's engine (pid, image path and start time match the run ledger)"
                .to_owned(),
            true,
        );
    } else {
        let ceiling = holder.map_or(Some(f64::INFINITY), |h| h.started_at);
        if let Some(ceiling) = ceiling {
            for r in rows {
                let Some(s) = r.started_at else { continue };
                if r.ppid != prev_pid
                    || r.pid == prev_pid
                    || !not_before(platform, s, prev.started_at)
                    || s >= ceiling
                {
                    continue;
                }
                add_tree(
                    r,
                    format!(
                        "orphaned child of the previous run's engine (pid {}), created after it started",
                        prev.pid
                    ),
                    false,
                );
            }
        }
    }
    LeftoverPlan {
        engine_verdict,
        targets: picked,
    }
}

/// `engineRecordFromProbe` (`leftover_reaper.ts:177`): the ledger's engine record once the engine shows
/// in the process table; spawn time and spawned command fill what the row lacks.
pub fn engine_record_from_probe(
    platform: &str,
    pid: u32,
    row: Option<&ProcRow>,
    spawned_cmd: &str,
    spawned_at: f64,
) -> EngineRecord {
    EngineRecord {
        pid,
        started_at: row.and_then(|r| r.started_at).unwrap_or(spawned_at),
        exe: if platform == "win32" {
            row.and_then(|r| r.exe.clone())
                .unwrap_or_else(|| spawned_cmd.to_owned())
        } else {
            spawned_cmd.to_owned()
        },
    }
}

/// `processListSpec` (`leftover_reaper.ts:190`): one process-table query, optionally narrowed to `pid`.
///
/// POSIX deviation (flagged in `PORTING.md`): the env adds `TZ=UTC0` beside `LC_ALL=C`, because
/// the TypeScript reads `lstart` back as LOCAL time through `Date` and std Rust has no time zone
/// database; with ps printing UTC, [`parse_process_list`] reading UTC yields the same epoch ms.
pub fn process_list_spec(
    platform: &str,
    pid: Option<NonZeroU32>,
    system_root: Option<&str>,
) -> CommandSpec {
    if platform == "win32" {
        let filter = pid
            .map(|p| format!(" -Filter 'ProcessId={p}'"))
            .unwrap_or_default();
        let script = format!(
            "$ErrorActionPreference = 'SilentlyContinue'; Get-CimInstance Win32_Process{filter} | ForEach-Object {{ [pscustomobject]@{{ \
p = $_.ProcessId; pp = $_.ParentProcessId; n = $_.Name; x = $_.ExecutablePath; \
t = [long](($_.KernelModeTime + $_.UserModeTime) / 10000); b = [long]($_.ReadTransferCount + $_.WriteTransferCount + $_.OtherTransferCount); \
c = $(if ($_.CreationDate) {{ ([DateTimeOffset]($_.CreationDate)).ToUnixTimeMilliseconds() }} else {{ $null }}) }} }} | ConvertTo-Json -Compress"
        );
        return CommandSpec::new(
            powershell_exe(system_root),
            vec![
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-Command".into(),
                script,
            ],
        );
    }
    let mut args: Vec<String> =
        pid.map_or_else(|| vec!["-e".into()], |p| vec!["-p".into(), p.to_string()]);
    args.extend(["-o".into(), "pid=,ppid=,lstart=,args=".into()]);
    CommandSpec {
        cmd: "ps".into(),
        args,
        env: vec![("LC_ALL".into(), "C".into()), ("TZ".into(), "UTC0".into())],
    }
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

/// `parseProcessList` (`leftover_reaper.ts:210`).
pub fn parse_process_list(platform: &str, stdout: &str) -> Vec<ProcRow> {
    let text = js::trim(stdout);
    if text.is_empty() {
        return Vec::new();
    }
    if platform == "win32" {
        let Ok(parsed) = serde_json::from_str::<Value>(text) else {
            return Vec::new();
        };
        let items = match parsed {
            Value::Array(a) => a,
            v => vec![v],
        };
        return items.iter().filter_map(parse_win_row).collect();
    }
    text.split('\n').filter_map(parse_ps_line).collect()
}

fn parse_win_row(item: &Value) -> Option<ProcRow> {
    let r = item.as_object()?;
    let num = |k: &str| r.get(k).and_then(Value::as_f64);
    Some(ProcRow {
        pid: num("p")?,
        ppid: num("pp")?,
        name: r
            .get("n")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        exe: r
            .get("x")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        command: None,
        started_at: num("c").filter(|c| c.is_finite() && *c > 0.0),
        cpu_ms: num("t").filter(|t| t.is_finite() && *t >= 0.0),
        io_bytes: num("b").filter(|b| b.is_finite() && *b >= 0.0),
    })
}

/// `PS_LINE` (`leftover_reaper.ts:208`): pid, ppid, weekday, month, day, `h:m:s`, 4-digit year, command.
fn parse_ps_line(line: &str) -> Option<ProcRow> {
    let s = line.trim_start_matches(js::is_ws);
    let (pid, s) = token(s)?;
    let (parent, s) = token(s)?;
    let (_weekday, s) = token(s)?;
    let (month, s) = token(s)?;
    let month = month.to_ascii_lowercase();
    let (day, s) = token(s)?;
    let (time, s) = token(s)?;
    let (year, s) = token(s)?;
    let mut hms = time.split(':');
    let (h, mi, sec) = (hms.next()?, hms.next()?, hms.next()?);
    let fields_ok = [pid, parent, day, h, mi, sec, year]
        .into_iter()
        .all(all_digits)
        && hms.next().is_none()
        && year.len() == 4;
    if !fields_ok {
        return None;
    }
    let command = js::trim(dot_tail(s)?).to_owned();
    let started = MONTHS
        .iter()
        .position(|m| *m == month)
        .map_or(f64::NAN, |m| {
            let m = f64::from(u8::try_from(m).unwrap_or(u8::MAX));
            js::local_ms(
                js::number(year),
                m,
                js::number(day),
                js::number(h),
                js::number(mi),
                js::number(sec),
            )
        });
    let first = command.split(js::is_ws).next().unwrap_or_default();
    Some(ProcRow {
        pid: js::number(pid),
        ppid: js::number(parent),
        name: base_name(first).to_owned(),
        exe: None,
        started_at: started.is_finite().then_some(started),
        command: Some(command),
        cpu_ms: None,
        io_bytes: None,
    })
}

/// `taskkillArgs` (`leftover_reaper.ts:270`): every proven pid named, no `/T`.
pub fn taskkill_args(pids: &[f64]) -> Vec<String> {
    let mut out = vec!["/F".to_owned()];
    for p in pids {
        out.extend(["/PID".to_owned(), js::fmt_num(*p)]);
    }
    out
}

/// A POSIX signal the reaper sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Signal {
    /// SIGTERM.
    Term,
    /// SIGKILL.
    Kill,
}

/// The OS side of enumeration and stopping, so the stop policy is tested with a fake table.
pub trait ProcessOps {
    /// `listProcesses` (`leftover_reaper.ts:250`): the whole table, or one pid.
    ///
    /// # Errors
    /// The query itself failed ("could not look", unlike "nothing is running").
    fn list(&mut self, pid: Option<NonZeroU32>) -> io::Result<Vec<ProcRow>>;
    /// Send `sig` to `pid` (POSIX); failures are ignored as in the TypeScript.
    fn signal(&mut self, pid: u32, sig: Signal);
    /// One `taskkill` naming `pids` (Windows); failures are ignored, survivors are the truth.
    fn taskkill(&mut self, pids: &[f64]);
    /// Wait `d`.
    fn pause(&mut self, d: Duration);
    /// Monotonic now.
    fn now(&mut self) -> Duration;
}

/// The real process table for `platform`, through `ps`/`kill` or the system's own table and `taskkill`.
#[derive(Debug, Clone)]
pub struct SystemProcesses {
    /// `process.platform` string.
    pub platform: String,
    /// `SystemRoot` (Windows paths).
    pub system_root: Option<String>,
    started: std::time::Instant,
}

impl SystemProcesses {
    /// The table of this machine.
    pub fn new(platform: impl Into<String>, system_root: Option<String>) -> Self {
        Self {
            platform: platform.into(),
            system_root,
            started: std::time::Instant::now(),
        }
    }
}

impl ProcessOps for SystemProcesses {
    #[cfg(windows)]
    fn list(&mut self, pid: Option<NonZeroU32>) -> io::Result<Vec<ProcRow>> {
        let rows = lucid_base::windows_processes::list(pid.map(NonZeroU32::get))?;
        let row = |p: lucid_base::windows_processes::Process| ProcRow {
            pid: f64::from(p.pid),
            ppid: f64::from(p.parent),
            name: p.name,
            exe: p.exe,
            command: None,
            started_at: p.started_at,
            cpu_ms: p.cpu_ms,
            io_bytes: p.io_bytes,
        };
        Ok(rows.into_iter().map(row).collect())
    }

    #[cfg(not(windows))]
    fn list(&mut self, pid: Option<NonZeroU32>) -> io::Result<Vec<ProcRow>> {
        let spec = process_list_spec(&self.platform, pid, self.system_root.as_deref());
        let out = run_with_timeout(&spec, Duration::from_secs(15))?;
        if !out.status.success() {
            // `ps -p <pid>` exits 1 when the pid is gone: an answer, not a failure.
            if pid.is_some() && self.platform != "win32" && out.status.code() == Some(1) {
                return Ok(Vec::new());
            }
            return Err(io::Error::other(format!(
                "{} exited {}",
                spec.cmd, out.status
            )));
        }
        Ok(parse_process_list(
            &self.platform,
            &String::from_utf8_lossy(&out.stdout),
        ))
    }

    fn signal(&mut self, pid: u32, sig: Signal) {
        let flag = match sig {
            Signal::Term => "-TERM",
            Signal::Kill => "-KILL",
        };
        let _ = run_with_timeout(
            &CommandSpec::new("kill", vec![flag.into(), pid.to_string()]),
            Duration::from_secs(5),
        );
    }

    fn taskkill(&mut self, pids: &[f64]) {
        let spec = CommandSpec::new(
            system32_exe("taskkill.exe", self.system_root.as_deref()),
            taskkill_args(pids),
        );
        let _ = run_with_timeout(&spec, Duration::from_secs(15));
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
#[non_exhaustive]
pub enum StopFate {
    /// Observed gone (by pid and creation time).
    Stopped,
    /// Still there, or not observable.
    StopFailed,
}

impl StopFate {
    /// The TypeScript string form.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::StopFailed => "stop-failed",
        }
    }
}

fn same(a: &ProcRow, b: &ProcRow) -> bool {
    a.pid == b.pid && a.started_at == b.started_at
}

/// Targets still alive as the SAME process; a failed listing counts all as alive.
fn survivors(ops: &mut impl ProcessOps, targets: &[ProcRow]) -> Vec<ProcRow> {
    match ops.list(None) {
        Ok(now) => targets
            .iter()
            .filter(|t| now.iter().any(|r| same(r, t)))
            .cloned()
            .collect(),
        Err(_) => targets.to_vec(),
    }
}

/// `stopProcesses` (`leftover_reaper.ts:298`): Windows one `taskkill /F`; POSIX SIGTERM, up to
/// `grace` (default 3s) for them to go, then SIGKILL. Returns `(pid, fate)` in target order. Never fails.
pub fn stop_processes(
    ops: &mut impl ProcessOps,
    targets: &[ProcRow],
    platform: &str,
    grace: Option<Duration>,
) -> Vec<(f64, StopFate)> {
    if targets.is_empty() {
        return Vec::new();
    }
    let grace = grace.unwrap_or(Duration::from_millis(3000));
    let win = platform == "win32";
    if win {
        ops.taskkill(&targets.iter().map(|t| t.pid).collect::<Vec<_>>());
    } else {
        for t in targets {
            if let Some(pid) = js::to_u32(t.pid) {
                ops.signal(pid, Signal::Term);
            }
        }
    }
    let mut left = survivors(ops, targets);
    let deadline = ops.now() + grace;
    while !left.is_empty() && ops.now() < deadline {
        ops.pause(Duration::from_millis(250));
        left = survivors(ops, &left);
    }
    if !left.is_empty() && !win {
        for t in &left {
            if let Some(pid) = js::to_u32(t.pid) {
                ops.signal(pid, Signal::Kill);
            }
        }
        ops.pause(Duration::from_millis(300));
        left = survivors(ops, &left);
    }
    targets
        .iter()
        .map(|t| {
            (
                t.pid,
                if left.iter().any(|l| same(l, t)) {
                    StopFate::StopFailed
                } else {
                    StopFate::Stopped
                },
            )
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn fixture() -> Value {
        serde_json::from_str(include_str!(
            "../../../../fixtures/lucid-shell/engine/reaper.json"
        ))
        .expect("fixture")
    }

    pub(crate) fn row(v: &Value) -> ProcRow {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let n = |k: &str| v.get(k).and_then(Value::as_f64);
        ProcRow {
            pid: n("pid").expect("pid"),
            ppid: n("ppid").expect("ppid"),
            name: s("name").expect("name"),
            exe: s("exe"),
            command: s("command"),
            started_at: n("startedAt"),
            cpu_ms: n("cpuMs"),
            io_bytes: n("ioBytes"),
        }
    }

    fn record(v: &Value) -> Option<EngineRecord> {
        v.as_object().map(|o| EngineRecord {
            pid: u32::try_from(o["pid"].as_u64().expect("pid")).expect("pid"),
            started_at: o["startedAt"].as_f64().expect("at"),
            exe: o["exe"].as_str().expect("exe").to_owned(),
        })
    }

    fn strs(v: &Value) -> Vec<String> {
        serde_json::from_value(v.clone()).expect("strings")
    }

    #[test]
    fn golden_roles_and_plans() {
        let f = fixture();
        for c in f["roleOf"].as_array().expect("roles") {
            assert_eq!(role_of(c["name"].as_str().expect("n")), c["role"], "{c}");
        }
        for c in f["plans"].as_array().expect("plans") {
            let rows: Vec<ProcRow> = c["rows"]
                .as_array()
                .expect("rows")
                .iter()
                .map(row)
                .collect();
            let platform = c["platform"].as_str().expect("p");
            let self_pid = u32::try_from(c["selfPid"].as_u64().expect("self")).expect("self");
            let plan = plan_leftovers(&rows, record(&c["prev"]).as_ref(), self_pid, platform, None);
            let want = &c["plan"];
            assert_eq!(
                plan.engine_verdict.as_str(),
                want["engineVerdict"],
                "{}",
                c["name"]
            );
            let wt: Vec<LeftoverTarget> = want["targets"]
                .as_array()
                .expect("targets")
                .iter()
                .map(|t| LeftoverTarget {
                    row: row(t),
                    role: t["role"].as_str().expect("r").into(),
                    why: t["why"].as_str().expect("w").into(),
                })
                .collect();
            assert_eq!(plan.targets, wt, "{}", c["name"]);
            let strict: Vec<f64> = rows
                .first()
                .map(|r0| {
                    strict_descendants(&rows, r0, platform)
                        .iter()
                        .map(|r| r.pid)
                        .collect()
                })
                .unwrap_or_default();
            assert_eq!(
                strict,
                serde_json::from_value::<Vec<f64>>(c["strict"].clone()).expect("strict"),
                "{}",
                c["name"]
            );
        }
    }

    #[test]
    fn the_program_in_front_of_the_engine_is_an_engine_too() {
        assert_eq!(role_of("lucid-engine-rs"), "engine");
        assert_eq!(role_of("lucid-engine-rs.exe"), "engine");
        assert_eq!(role_of("lucid-engine-rs2"), "helper");
    }

    #[test]
    fn golden_records_specs_and_parsing() {
        let f = fixture();
        for c in f["record"].as_array().expect("record") {
            let r = c["row"].is_object().then(|| row(&c["row"]));
            let got = engine_record_from_probe(
                c["platform"].as_str().expect("p"),
                5,
                r.as_ref(),
                c["cmd"].as_str().expect("c"),
                c["at"].as_f64().expect("at"),
            );
            assert_eq!(Some(got), record(&c["record"]));
        }
        for c in f["listSpec"].as_array().expect("spec") {
            let pid = c["pid"]
                .as_u64()
                .map(|p| NonZeroU32::new(u32::try_from(p).expect("pid")).expect("nonzero"));
            let platform = c["platform"].as_str().expect("p");
            let got = process_list_spec(platform, pid, None);
            let s = &c["spec"];
            assert_eq!(
                (got.cmd.as_str(), got.args.clone()),
                (s["cmd"].as_str().expect("cmd"), strs(&s["args"]))
            );
            let mut want_env: Vec<(String, String)> = s
                .get("env")
                .and_then(Value::as_object)
                .map(|e| {
                    e.iter()
                        .map(|(k, v)| (k.clone(), v.as_str().expect("v").to_owned()))
                        .collect()
                })
                .unwrap_or_default();
            if platform != "win32" {
                want_env.push(("TZ".into(), "UTC0".into())); // the flagged deviation
            }
            assert_eq!(got.env, want_env);
        }
        for c in f["parse"].as_array().expect("parse") {
            let got = parse_process_list(
                c["platform"].as_str().expect("p"),
                c["stdout"].as_str().expect("s"),
            );
            let want: Vec<ProcRow> = c["rows"]
                .as_array()
                .expect("rows")
                .iter()
                .map(row)
                .collect();
            assert_eq!(got, want, "{c}");
        }
        assert_eq!(taskkill_args(&[1.0, 22.0, 333.0]), strs(&f["taskkill"]));
    }

    /// A process table where SIGTERM kills only the pids in `term_dies`, SIGKILL kills the rest.
    struct FakeTable {
        rows: Vec<ProcRow>,
        term_dies: Vec<u32>,
        clock: Duration,
        signals: Vec<(u32, Signal)>,
        list_fails: bool,
    }

    impl ProcessOps for FakeTable {
        fn list(&mut self, _pid: Option<NonZeroU32>) -> io::Result<Vec<ProcRow>> {
            if self.list_fails {
                Err(io::Error::other("ps failed"))
            } else {
                Ok(self.rows.clone())
            }
        }
        fn signal(&mut self, pid: u32, sig: Signal) {
            self.signals.push((pid, sig));
            if sig == Signal::Kill || self.term_dies.contains(&pid) {
                self.rows.retain(|r| r.pid != f64::from(pid));
            }
        }
        fn taskkill(&mut self, pids: &[f64]) {
            self.rows.retain(|r| !pids.contains(&r.pid));
        }
        fn pause(&mut self, d: Duration) {
            self.clock += d;
        }
        fn now(&mut self) -> Duration {
            self.clock
        }
    }

    fn proc(pid: u32) -> ProcRow {
        ProcRow {
            pid: f64::from(pid),
            ppid: 1.0,
            name: "x".into(),
            exe: None,
            command: None,
            started_at: Some(1000.0),
            cpu_ms: None,
            io_bytes: None,
        }
    }

    #[test]
    fn stop_escalates_to_sigkill_after_grace() {
        let mut t = FakeTable {
            rows: vec![proc(10), proc(11)],
            term_dies: vec![10],
            clock: Duration::ZERO,
            signals: Vec::new(),
            list_fails: false,
        };
        let targets = t.rows.clone();
        let fate = stop_processes(&mut t, &targets, "linux", None);
        assert_eq!(fate, [(10.0, StopFate::Stopped), (11.0, StopFate::Stopped)]);
        assert_eq!(
            t.signals,
            [(10, Signal::Term), (11, Signal::Term), (11, Signal::Kill)]
        );
        assert!(t.clock >= Duration::from_millis(3300));
    }

    #[test]
    fn unobservable_stop_is_never_reported_as_stopped() {
        let mut t = FakeTable {
            rows: vec![proc(10)],
            term_dies: vec![10],
            clock: Duration::ZERO,
            signals: Vec::new(),
            list_fails: true,
        };
        let targets = t.rows.clone();
        assert_eq!(
            stop_processes(&mut t, &targets, "win32", Some(Duration::from_millis(500))),
            [(10.0, StopFate::StopFailed)]
        );
        assert_eq!(t.signals, []);
    }
}
