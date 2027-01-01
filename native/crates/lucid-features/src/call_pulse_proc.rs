// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The process-table side of [`call_pulse`](crate::call_pulse) (port of `desktop/call_pulse_proc.ts`, P-LIVENESS.1,
//! ADR-0418): which processes are the agent's work and not its core, and stopping those an open call started. The tree
//! walk and the verified kill are the leftover reaper's.

use std::collections::HashMap;
use std::time::Duration;

use lucid_base::leftover_reaper::{
    ProcRow, ProcessOps, StopFate, list_until, stop_processes, strict_descendants,
};

use crate::call_pulse::{PulseProc, WorkerProcs, call_processes};

/// The agent's core is the chain that boots it: the child, and any process started within this long of its own parent
/// while that parent is core (a shim's real program, a sandbox wrapper). A tool's process never is: a tool call needs a
/// model's turn first, which takes far longer.
const CORE_CHAIN_MS: f64 = 5_000.0;
/// For stopping, with both looks.
const STOP_WAIT: Duration = Duration::from_secs(10);

/// A process, and when it started: finer than the whole seconds of the table where the system says so.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "a row and its time")]
pub struct Worker {
    /// The row of the table.
    pub row: ProcRow,
    /// Epoch ms.
    pub at: Option<f64>,
}

impl PulseProc for Worker {
    fn pid(&self) -> u32 {
        self.row.pid
    }
    fn name(&self) -> &str {
        &self.row.name
    }
    fn started_at(&self) -> Option<f64> {
        self.at
    }
    fn cpu_ms(&self) -> Option<f64> {
        self.row.cpu_ms
    }
    fn io_bytes(&self) -> Option<f64> {
        self.row.io_bytes
    }
}

/// How long each process of a table has run, ms, by its row. `None`: not known. Read it right after the table.
#[cfg(target_os = "linux")]
pub fn ages() -> impl Fn(&ProcRow) -> Option<f64> {
    // SAFETY: the call takes no pointers.
    let per_second = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    let per_second = u32::try_from(per_second).ok().filter(|n| *n > 0);
    let up = std::fs::read_to_string("/proc/uptime").ok();
    let up: Option<f64> = up.and_then(|text| text.split(' ').next()?.parse().ok());
    move |row| {
        let ticks = u32::try_from(row.start_ticks?).ok()?;
        Some((up? - f64::from(ticks) / f64::from(per_second?)) * 1000.0)
    }
}

/// How long each process of a table has run, ms, by its row. `None`: not known. Read it right after the table.
#[cfg(not(target_os = "linux"))]
pub fn ages() -> impl Fn(&ProcRow) -> Option<f64> {
    let now = now_ms();
    move |row| Some(now - row.started_at?)
}

/// Now, epoch ms.
fn now_ms() -> f64 {
    std::time::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_secs_f64()
        * 1000.0
}

/// The processes that work under the agent `root`, or `None` when it is not in `rows`: a failed or stale look proves
/// nothing. `age` is one of [`ages`], and `now` the epoch ms it was read at.
pub fn worker_processes(
    rows: &[ProcRow],
    root: u32,
    platform: &str,
    now: f64,
    age: impl Fn(&ProcRow) -> Option<f64>,
) -> Option<WorkerProcs<Worker>> {
    let root = rows.iter().find(|r| r.pid == root)?;
    root.started_at?;
    let at = |row: &ProcRow| age(row).map(|age| now - age).or(row.started_at);
    let mut core = HashMap::from([(root.pid, at(root)?)]);
    let mut procs = Vec::new();
    // Parents come before their children.
    for row in strict_descendants(rows, root, platform) {
        let started = at(row);
        let boots = core
            .get(&row.ppid)
            .zip(started)
            .is_some_and(|(parent, started)| started - parent <= CORE_CHAIN_MS);
        if boots {
            core.extend(started.map(|started| (row.pid, started)));
        } else {
            procs.push(Worker {
                row: row.clone(),
                at: started,
            });
        }
    }
    let measurable = platform == "win32"
        && procs
            .iter()
            .all(|p| p.row.cpu_ms.is_some() && p.row.io_bytes.is_some());
    Some(WorkerProcs { procs, measurable })
}

/// One look at the processes that work under the agent `root`. `None`: it could not be taken.
pub fn look(ops: &mut impl ProcessOps, root: u32, platform: &str) -> Option<WorkerProcs<Worker>> {
    let end = ops.now() + Duration::from_secs(5);
    let rows = list_until(ops, None, end).ok()?;
    worker_processes(&rows, root, platform, now_ms(), ages())
}

/// What became of the processes of a call, by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct StoppedCall {
    /// These are gone.
    pub stopped: Vec<String>,
    /// These may still run.
    pub failed: Vec<String>,
}

/// Stops the live processes that the call open since `call_started_at` (epoch ms) started, and only those: after a
/// fresh look, by the rule the verdict uses, with a kill that checks the process first. Blocks.
pub fn stop_call_processes(
    ops: &mut impl ProcessOps,
    root: u32,
    call_started_at: f64,
    platform: &str,
) -> StoppedCall {
    let Some(work) = look(ops, root, platform) else {
        return StoppedCall::default();
    };
    let targets: Vec<ProcRow> = call_processes(&work, call_started_at)
        .into_iter()
        .map(|p| p.row.clone())
        .collect();
    let end = ops.now() + STOP_WAIT;
    let fate = stop_processes(ops, &targets, platform, None, end);
    let mut out = StoppedCall::default();
    for (row, (_, fate)) in targets.into_iter().zip(fate) {
        match fate {
            StopFate::Stopped => out.stopped.push(row.name),
            StopFate::StopFailed => out.failed.push(row.name),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pid: u32, parent: u32, at: f64) -> ProcRow {
        ProcRow {
            pid,
            ppid: parent,
            name: format!("p{pid}"),
            exe: None,
            command: None,
            argv0: None,
            started_at: Some(at),
            start_ticks: None,
            holder: false,
            cpu_ms: None,
            io_bytes: None,
        }
    }

    #[test]
    fn what_boots_the_agent_is_no_work() {
        // A wrapper, the agent in it, and a tool that starts another process at once.
        let rows = [
            row(10, 1, 0.0),
            row(11, 10, 1_000.0),
            row(12, 11, 60_000.0),
            row(13, 12, 61_000.0),
            row(14, 1, 60_000.0),
        ];
        let work = worker_processes(&rows, 10, "linux", 0.0, |_| None).expect("the agent");
        let pids: Vec<u32> = work.procs.iter().map(PulseProc::pid).collect();
        assert_eq!(pids, [12, 13]);
        assert!(!work.measurable, "only Windows counts");
        assert!(worker_processes(&rows, 99, "linux", 0.0, |_| None).is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_is_as_old_as_it_is() {
        let before = std::time::Instant::now();
        let mut child = std::process::Command::new("sleep")
            .arg("5")
            .spawn()
            .expect("sleep");
        std::thread::sleep(Duration::from_millis(300));
        let mut ops = lucid_base::leftover_reaper::SystemProcesses::new();
        let rows = ops.list(None, Duration::from_secs(5)).expect("a list");
        let age = ages();
        let row = rows.iter().find(|r| r.pid == child.id()).expect("sleep");
        let age = age(row).expect("an age");
        let most = before.elapsed().as_secs_f64() * 1000.0 + 50.0;
        child.kill().expect("killed");
        child.wait().expect("over");
        assert!((250.0..=most).contains(&age), "{age} of {most}");
    }
}
