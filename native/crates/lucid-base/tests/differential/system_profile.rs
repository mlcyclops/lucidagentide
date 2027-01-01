// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

#![expect(
    clippy::too_many_lines,
    reason = "one case-table test mirrors the TS differential driver"
)]
#![expect(
    clippy::unwrap_used,
    reason = "test code: a panic is the assertion, fixtures are known-good"
)]

use std::collections::HashMap;
use std::io;

use lucid_base::exe_path::powershell_exe;
use lucid_base::system_profile::{
    CpuInfo, CpuTotals, ProcGroup, ProcRow, ProfileIo, SystemSnapshot, aggregate_procs,
    assess_system, busy_pct, cpu_totals, fmt_mb, parse_cpu_time, parse_ps_processes,
    parse_unix_processes, sample_system, top_processes, unix_proc_name,
};
use serde_json::{Value, json};

fn cpus(v: &Value) -> Vec<CpuInfo> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|c| CpuInfo {
            model: c["model"].as_str().unwrap().into(),
            speed: u32::try_from(c["speed"].as_u64().unwrap()).unwrap(),
            times: c["times"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| (p[0].as_str().unwrap().into(), p[1].as_f64().unwrap()))
                .collect(),
        })
        .collect()
}

fn totals(v: &Value) -> CpuTotals {
    CpuTotals {
        busy: v["busy"].as_f64().unwrap(),
        total: v["total"].as_f64().unwrap(),
    }
}

fn snapshot_out(s: &SystemSnapshot) -> Value {
    json!({
        "cpuModel": s.cpu_model,
        "cores": s.cores,
        "speedMHz": s.speed_mhz,
        "cpuBusyPct": s.cpu_busy_pct,
        "memTotalMB": s.mem_total_mb,
        "memFreeMB": s.mem_free_mb,
    })
}

fn snapshot_in(v: &Value) -> SystemSnapshot {
    let u = |k: &str| v[k].as_u64().unwrap();
    SystemSnapshot {
        cpu_model: v["cpuModel"].as_str().unwrap().into(),
        cores: u32::try_from(u("cores")).unwrap(),
        speed_mhz: u32::try_from(u("speedMHz")).unwrap(),
        cpu_busy_pct: v["cpuBusyPct"].as_u64().map(|p| u32::try_from(p).unwrap()),
        mem_total_mb: u("memTotalMB"),
        mem_free_mb: u("memFreeMB"),
    }
}

fn rows_out(rows: &[ProcRow]) -> Value {
    json!(
        rows.iter()
            .map(|r| json!({ "name": r.name, "memMB": r.mem_mb, "cpuSec": r.cpu_sec }))
            .collect::<Vec<_>>()
    )
}

fn groups_out(groups: &[ProcGroup]) -> Value {
    json!(
        groups
            .iter()
            .map(|g| json!({ "name": g.name, "count": g.count, "memMB": g.mem_mb, "cpuSec": g.cpu_sec }))
            .collect::<Vec<_>>()
    )
}

/// The TS sample io: first and second `cpus()` reading (null = throws), memory in bytes.
struct CaseIo<'a> {
    input: &'a Value,
    calls: u32,
}

impl ProfileIo for CaseIo<'_> {
    fn cpus(&mut self) -> io::Result<Vec<CpuInfo>> {
        let key = if self.calls == 0 { "first" } else { "second" };
        self.calls += 1;
        let r = &self.input[key];
        if r.is_null() {
            return Err(io::Error::other("boom"));
        }
        Ok(cpus(r))
    }
    fn totalmem(&mut self) -> u64 {
        self.input["totalmem"].as_u64().unwrap()
    }
    fn freemem(&mut self) -> u64 {
        self.input["freemem"].as_u64().unwrap()
    }
    fn sleep(&mut self, _ms: u64) {}
}

#[test]
fn diff_system_profile() {
    let all = super::common::fixture();
    let fx = &all["system_profile"];
    let cases = |f: &str| {
        let list = fx[f].as_array().unwrap().clone();
        assert!(list.len() >= 10, "{f}");
        list
    };

    for c in cases("cpuTotals") {
        let got = cpu_totals(&cpus(&c["input"]));
        assert_eq!(got, totals(&c["output"]), "cpuTotals {}", c["input"]);
    }
    for c in cases("busyPct") {
        let i = &c["input"];
        let got = busy_pct(totals(&i["prev"]), totals(&i["next"]));
        assert_eq!(json!(got), c["output"], "busyPct {i}");
    }
    for c in cases("sampleSystem") {
        let mut io = CaseIo {
            input: &c["input"],
            calls: 0,
        };
        let got = sample_system(&mut io, 0);
        assert_eq!(
            snapshot_out(&got),
            c["output"],
            "sampleSystem {}",
            c["input"]
        );
    }
    for c in cases("assessSystem") {
        let v = assess_system(&snapshot_in(&c["input"]));
        let got = json!({ "level": v.level.as_str(), "weakCpu": v.weak_cpu, "reasons": v.reasons });
        assert_eq!(got, c["output"], "assessSystem {}", c["input"]);
    }
    for c in cases("fmtMB") {
        let got = fmt_mb(c["input"].as_f64().unwrap());
        assert_eq!(json!(got), c["output"], "fmtMB {}", c["input"]);
    }
    for c in cases("parsePsProcesses") {
        let got = parse_ps_processes(c["input"].as_str().unwrap());
        assert_eq!(
            rows_out(&got),
            c["output"],
            "parsePsProcesses {}",
            c["input"]
        );
    }
    for c in cases("parseUnixProcesses") {
        let got = parse_unix_processes(c["input"].as_str().unwrap());
        assert_eq!(
            rows_out(&got),
            c["output"],
            "parseUnixProcesses {}",
            c["input"]
        );
    }
    for c in cases("unixProcName") {
        let got = unix_proc_name(c["input"].as_str().unwrap());
        assert_eq!(json!(got), c["output"], "unixProcName {}", c["input"]);
    }
    for c in cases("parseCpuTime") {
        let got = parse_cpu_time(c["input"].as_str().unwrap());
        assert_eq!(json!(got), c["output"], "parseCpuTime {}", c["input"]);
    }
    for c in cases("aggregateProcs") {
        let i = &c["input"];
        let rows: Vec<ProcRow> = i["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| ProcRow {
                name: r["name"].as_str().unwrap().into(),
                mem_mb: r["memMB"].as_u64().unwrap(),
                cpu_sec: r["cpuSec"].as_i64(),
            })
            .collect();
        let top = usize::try_from(i["top"].as_u64().unwrap()).unwrap();
        let got = aggregate_procs(&rows, top);
        assert_eq!(groups_out(&got), c["output"], "aggregateProcs {i}");
    }
    let env = HashMap::new();
    let pwsh = powershell_exe(&env);
    for c in cases("topProcesses") {
        let i = &c["input"];
        let mut argv: Vec<String> = Vec::new();
        let groups = top_processes(
            i["platform"].as_str().unwrap(),
            &env,
            |a| {
                argv = a.to_vec();
                match i["out"].as_str() {
                    Some(out) => Ok(out.to_string()),
                    None => Err(io::Error::other("denied")),
                }
            },
            usize::try_from(i["top"].as_u64().unwrap()).unwrap(),
        );
        if argv.first() == Some(&pwsh) {
            argv[0] = "<powershell>".into();
        }
        let got = json!({ "argv": argv, "groups": groups_out(&groups) });
        assert_eq!(got, c["output"], "topProcesses {i}");
    }
}
