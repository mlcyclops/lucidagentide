// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `system`: `/api/system` of `desktop/dev.ts`, the machine's load and its heaviest processes, over
//! [`lucid_base::system_profile`], and `/api/kgw/system`, the load's verdict alone, from the same reading. The reading
//! of the processors is ported for Linux; elsewhere the requests are lent to the TypeScript engine, which reads them
//! through bun.

use std::fs;
use std::io;
use std::process::Command;
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use lucid_base::child::run_bounded;
use lucid_base::system_profile::{
    CpuInfo, ProfileIo, SystemSnapshot, assess_system, sample_system, top_processes,
};
use serde_json::{Value, json};

use crate::local::{Asked, Local, Outcome};

/// How long one reading answers the requests that do not ask for a fresh one.
const KEPT: Duration = Duration::from_secs(5);
/// The window between the two readings of the processor times.
const SAMPLE_MS: u64 = 250;
const LISTING_WAIT: Duration = Duration::from_secs(8);
const LISTING_MOST: u64 = 4 * 1024 * 1024;
const MOST_PROCESSES: usize = 10;
/// The kernel counts processor time in ticks of this length (`USER_HZ` is 100).
const TICK_MS: f64 = 10.0;

/// `os.cpus()`, `os.totalmem()` and `os.freemem()` as bun reads them on Linux.
struct Proc;

/// The processors: the times of `/proc/stat`, the model of `/proc/cpuinfo` and the clock of `cpufreq`.
fn processors(stat: &str, cpuinfo: &str, clock_khz: impl Fn(&str) -> Option<u64>) -> Vec<CpuInfo> {
    let mut models = cpuinfo
        .lines()
        .filter_map(|l| l.strip_prefix("model name")?.split_once(':'))
        .map(|(_, model)| model.trim());
    stat.lines()
        .filter_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            let name = fields.next()?;
            let number = name.strip_prefix("cpu")?;
            if number.is_empty() {
                return None;
            }
            let ticks: Vec<f64> = fields.map(|f| f.parse().unwrap_or(0.0)).collect();
            let time = |at: usize| ticks.get(at).copied().unwrap_or(0.0) * TICK_MS;
            // user, nice, system, idle, iowait (not counted), irq.
            let times = [
                ("user", 0),
                ("nice", 1),
                ("sys", 2),
                ("idle", 3),
                ("irq", 5),
            ]
            .map(|(state, at)| (state.to_owned(), time(at)));
            Some(CpuInfo {
                model: models.next().unwrap_or("unknown").to_owned(),
                speed: clock_khz(name)
                    .map_or(0, |khz| u32::try_from(khz / 1000).unwrap_or(u32::MAX)),
                times: times.into(),
            })
        })
        .collect()
}

/// The `name:` line of `/proc/meminfo`, in bytes.
fn memory(meminfo: &str, name: &str) -> u64 {
    meminfo
        .lines()
        .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))
        .and_then(|rest| rest.split_ascii_whitespace().next()?.parse::<u64>().ok())
        .map_or(0, |kib| kib.saturating_mul(1024))
}

impl ProfileIo for Proc {
    fn cpus(&mut self) -> io::Result<Vec<CpuInfo>> {
        let stat = fs::read_to_string("/proc/stat")?;
        let cpuinfo = fs::read_to_string("/proc/cpuinfo")?;
        Ok(processors(&stat, &cpuinfo, |cpu| {
            let file = format!("/sys/devices/system/cpu/{cpu}/cpufreq/scaling_cur_freq");
            fs::read_to_string(file).ok()?.trim().parse().ok()
        }))
    }

    fn totalmem(&mut self) -> u64 {
        fs::read_to_string("/proc/meminfo").map_or(0, |m| memory(&m, "MemTotal"))
    }

    fn freemem(&mut self) -> u64 {
        fs::read_to_string("/proc/meminfo").map_or(0, |m| memory(&m, "MemAvailable"))
    }

    fn sleep(&mut self, ms: u64) {
        thread::sleep(Duration::from_millis(ms));
    }
}

/// One `ps` listing. The program and its arguments are fixed.
fn listing(argv: &[String]) -> io::Result<String> {
    let (program, rest) = argv.split_first().ok_or(io::ErrorKind::InvalidInput)?;
    let mut command = Command::new(program);
    command.args(rest);
    let ran = run_bounded(command, LISTING_WAIT, LISTING_MOST)?;
    if ran.code != Some(0) {
        return Err(io::Error::other("ps failed"));
    }
    Ok(String::from_utf8_lossy(&ran.stdout).into_owned())
}

/// The machine's load, read now: it watches the processors for [`SAMPLE_MS`]. `None` where the
/// reading is not ported.
pub(crate) fn snapshot() -> Option<SystemSnapshot> {
    cfg!(target_os = "linux").then(|| sample_system(&mut Proc, SAMPLE_MS))
}

/// The snapshot, its verdict and the processes, read now.
fn read() -> Value {
    let snap = sample_system(&mut Proc, SAMPLE_MS);
    let verdict = assess_system(&snap);
    let env: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let procs: Vec<Value> = top_processes("linux", &env, listing, MOST_PROCESSES)
        .into_iter()
        .map(
            |p| json!({ "name": p.name, "count": p.count, "memMB": p.mem_mb, "cpuSec": p.cpu_sec }),
        )
        .collect();
    json!({
        "snap": {
            "cpuModel": snap.cpu_model,
            "cores": snap.cores,
            "speedMHz": snap.speed_mhz,
            "cpuBusyPct": snap.cpu_busy_pct,
            "memTotalMB": snap.mem_total_mb,
            "memFreeMB": snap.mem_free_mb,
        },
        "verdict": {
            "level": verdict.level.as_str(),
            "weakCpu": verdict.weak_cpu,
            "reasons": verdict.reasons,
        },
        "procs": procs,
    })
}

/// The machine's load.
#[derive(Debug, Default)]
pub struct System {
    kept: Mutex<Option<(Instant, Value)>>,
}

impl Local for System {
    fn group(&self) -> &'static str {
        "system"
    }

    fn answer(&self, asked: &Asked<'_>, _body: &[u8]) -> Outcome {
        if !cfg!(target_os = "linux") {
            return Outcome::Pass;
        }
        // Held over the reading, so requests that come together read once.
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let verdict_only = asked.path == "/api/kgw/system";
        let fresh = !verdict_only && asked.param("fresh").as_deref() == Some("1");
        let data = match &*kept {
            Some((at, data)) if !fresh && at.elapsed() <= KEPT => data.clone(),
            _ => {
                let data = read();
                *kept = Some((Instant::now(), data.clone()));
                data
            }
        };
        if verdict_only {
            return Outcome::data(&json!({
                "level": data["verdict"]["level"],
                "cpuBusyPct": data["snap"]["cpuBusyPct"],
                "memFreeMB": data["snap"]["memFreeMB"],
            }));
        }
        Outcome::data(&data)
    }
}

#[cfg(test)]
mod tests {
    use super::{memory, processors};

    #[test]
    fn processor_times_are_those_bun_reports() {
        let stat = "cpu  9 9 9 9 9 9 9\ncpu0 704983 251595 133503 10519418 34383 39524 1661456 0\nintr 1\n";
        let cpuinfo = "processor\t: 0\nmodel name\t: A CPU @ 2.40GHz\n";
        let cpus = processors(stat, cpuinfo, |cpu| (cpu == "cpu0").then_some(2_400_000));
        assert_eq!(cpus.len(), 1);
        assert_eq!((&*cpus[0].model, cpus[0].speed), ("A CPU @ 2.40GHz", 2400));
        let times: Vec<(&str, f64)> = cpus[0].times.iter().map(|(k, v)| (&**k, *v)).collect();
        assert_eq!(
            times,
            [
                ("user", 7_049_830.0),
                ("nice", 2_515_950.0),
                ("sys", 1_335_030.0),
                ("idle", 105_194_180.0),
                ("irq", 395_240.0),
            ]
        );
        assert_eq!(
            memory("MemTotal: 2 kB\nMemAvailable:  3 kB\n", "MemAvailable"),
            3072
        );
        assert_eq!(memory("", "MemTotal"), 0);
    }
}
