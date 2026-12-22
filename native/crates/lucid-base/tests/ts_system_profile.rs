// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/system_profile.test.ts` (18 tests).

use std::collections::HashMap;
use std::io;

use lucid_base::exe_path::powershell_exe;
use lucid_base::system_profile::{
    CPU_CRIT_PCT, CPU_HIGH_PCT, CpuInfo, CpuTotals, MEM_CRIT_MB, ProcGroup, ProcRow, ProfileIo,
    SystemLevel, SystemSnapshot, SystemVerdict, aggregate_procs, assess_system, busy_pct,
    cpu_totals, fmt_mb, parse_cpu_time, parse_ps_processes, parse_unix_processes, sample_system,
    top_processes,
};
use serde_json::json;

const MIB: u64 = 1024 * 1024;

fn snap() -> SystemSnapshot {
    SystemSnapshot {
        cpu_model: "Test CPU".into(),
        cores: 8,
        speed_mhz: 3200,
        cpu_busy_pct: Some(20),
        mem_total_mb: 16384,
        mem_free_mb: 8000,
    }
}

fn totals(busy: f64, total: f64) -> CpuTotals {
    CpuTotals { busy, total }
}

fn cpu(model: &str, speed: u32, times: &[(&str, f64)]) -> CpuInfo {
    CpuInfo {
        model: model.into(),
        speed,
        times: times.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
    }
}

fn row(name: &str, mem_mb: u64, cpu_sec: Option<i64>) -> ProcRow {
    ProcRow {
        name: name.into(),
        mem_mb,
        cpu_sec,
    }
}

#[test]
fn ts_system_profile_busy_pct_is_the_busy_share_of_the_window_clamped_to_0_100() {
    assert_eq!(
        busy_pct(totals(100.0, 1000.0), totals(190.0, 1100.0)),
        Some(90)
    );
    assert_eq!(busy_pct(totals(0.0, 0.0), totals(50.0, 100.0)), Some(50));
}

#[test]
fn ts_system_profile_an_empty_or_regressed_window_is_null_evidence_only_never_a_guess() {
    assert_eq!(busy_pct(totals(10.0, 100.0), totals(10.0, 100.0)), None);
    assert_eq!(busy_pct(totals(10.0, 100.0), totals(5.0, 90.0)), None);
}

#[test]
fn ts_system_profile_cpu_totals_aggregates_every_core_and_counts_everything_but_idle_as_busy() {
    let t = cpu_totals(&[
        cpu("", 0, &[("user", 10.0), ("sys", 5.0), ("idle", 85.0)]),
        cpu("", 0, &[("user", 20.0), ("sys", 5.0), ("idle", 75.0)]),
    ]);
    assert_eq!(t, totals(40.0, 200.0));
}

struct FakeIo {
    call: u32,
    broken: bool,
}

impl ProfileIo for FakeIo {
    fn cpus(&mut self) -> io::Result<Vec<CpuInfo>> {
        if self.broken {
            return Err(io::Error::other("boom"));
        }
        self.call += 1;
        let n = f64::from(self.call * 100);
        Ok(vec![cpu("Weak CPU", 1600, &[("user", n), ("idle", n)])])
    }
    fn totalmem(&mut self) -> u64 {
        8 * 1024 * MIB
    }
    fn freemem(&mut self) -> u64 {
        1024 * MIB
    }
    fn sleep(&mut self, _ms: u64) {}
}

#[test]
fn ts_system_profile_sample_system_uses_the_injected_io_and_never_throws() {
    let s = sample_system(
        &mut FakeIo {
            call: 0,
            broken: false,
        },
        0,
    );
    assert_eq!(s.cpu_model, "Weak CPU");
    assert_eq!(s.cores, 1);
    assert_eq!(s.cpu_busy_pct, Some(50));
    assert_eq!(s.mem_total_mb, 8192);
    let broken = sample_system(
        &mut FakeIo {
            call: 0,
            broken: true,
        },
        0,
    );
    assert_eq!(broken.cpu_busy_pct, None);
    // the fail-open contract, end to end
    assert_eq!(assess_system(&broken).level, SystemLevel::Ok);
}

#[test]
fn ts_system_profile_a_healthy_strong_machine_is_ok_with_no_reasons() {
    assert_eq!(
        assess_system(&snap()),
        SystemVerdict {
            level: SystemLevel::Ok,
            weak_cpu: false,
            reasons: vec![],
        }
    );
}

#[test]
fn ts_system_profile_weak_cpu_high_load_blocked_with_human_reasons() {
    let v = assess_system(&SystemSnapshot {
        cores: 4,
        cpu_busy_pct: Some(CPU_HIGH_PCT),
        ..snap()
    });
    assert_eq!(v.level, SystemLevel::Blocked);
    assert!(v.weak_cpu);
    assert!(v.reasons.len() >= 2);
}

#[test]
fn ts_system_profile_weak_cpu_low_memory_blocked_the_same_pressure_on_a_strong_machine_is_only_strained()
 {
    let weak = SystemSnapshot {
        cores: 2,
        mem_free_mb: 900,
        ..snap()
    };
    assert_eq!(assess_system(&weak).level, SystemLevel::Blocked);
    let strong = SystemSnapshot {
        mem_free_mb: 1200,
        ..snap()
    };
    assert_eq!(assess_system(&strong).level, SystemLevel::Strained);
}

#[test]
fn ts_system_profile_critical_lines_block_even_a_strong_machine() {
    let cpu_crit = SystemSnapshot {
        cpu_busy_pct: Some(CPU_CRIT_PCT),
        ..snap()
    };
    assert_eq!(assess_system(&cpu_crit).level, SystemLevel::Blocked);
    let mem_crit = SystemSnapshot {
        mem_free_mb: MEM_CRIT_MB - 1,
        ..snap()
    };
    assert_eq!(assess_system(&mem_crit).level, SystemLevel::Blocked);
}

#[test]
fn ts_system_profile_a_slow_clock_counts_as_weak_even_with_many_cores() {
    let s = SystemSnapshot {
        cores: 8,
        speed_mhz: 1500,
        cpu_busy_pct: Some(90),
        ..snap()
    };
    assert_eq!(assess_system(&s).level, SystemLevel::Blocked);
}

#[test]
fn ts_system_profile_no_evidence_never_raises_the_level_unknown_busy_zeroed_snapshot() {
    let unknown = SystemSnapshot {
        cpu_busy_pct: None,
        ..snap()
    };
    assert_eq!(assess_system(&unknown).level, SystemLevel::Ok);
    let zeroed = SystemSnapshot {
        cpu_model: String::new(),
        cores: 0,
        speed_mhz: 0,
        cpu_busy_pct: None,
        mem_total_mb: 0,
        mem_free_mb: 0,
    };
    assert_eq!(assess_system(&zeroed).level, SystemLevel::Ok);
}

#[test]
fn ts_system_profile_fmt_mb_renders_gb_with_one_decimal_under_10() {
    assert_eq!(fmt_mb(1536.0), "1.5 GB");
    assert_eq!(fmt_mb(16384.0), "16 GB");
    assert_eq!(fmt_mb(900.0), "900 MB");
}

#[test]
fn ts_system_profile_powershell_json_parses_array_and_the_single_object_shape_torn_input() {
    let rows = parse_ps_processes(
        &json!([
            { "ProcessName": "chrome", "Id": 1, "CPU": 120.7, "WorkingSet64": 500 * MIB },
            { "ProcessName": "chrome", "Id": 2, "CPU": 60.2, "WorkingSet64": 300 * MIB },
            { "ProcessName": "Code", "Id": 3, "WorkingSet64": 900 * MIB },
        ])
        .to_string(),
    );
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[2], row("Code", 900, None));
    let one = json!({ "ProcessName": "one", "WorkingSet64": MIB }).to_string();
    assert_eq!(parse_ps_processes(&one).len(), 1);
    assert_eq!(parse_ps_processes("{torn"), []);
}

#[test]
fn ts_system_profile_unix_ps_parses_rss_time_command_no_header_torn_lines_contribute_nothing() {
    let rows = parse_unix_processes(
        "RSS TIME COMMAND\n2048000 1:02.50 /usr/bin/node server.js --x\nnot a row\n4096 0:00.00 bash",
    );
    assert_eq!(rows[0], row("node", 2000, Some(63)));
    assert_eq!(rows.len(), 2);
    assert_eq!(parse_unix_processes(""), []);
}

#[test]
fn ts_system_profile_unix_names_app_bundles_incl_helpers_spaces_map_to_the_app_name_linux_plain_names_kept()
 {
    let rows = parse_unix_processes(
        &[
            "409600 10:00.00 /Applications/Google Chrome.app/Contents/MacOS/Google Chrome --flag",
            "204800 01:00:00 /Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Helpers/Google Chrome Helper (Renderer).app/Contents/MacOS/Google Chrome Helper (Renderer) --type=renderer",
            "102400 2-01:00:00 firefox-esr -P default",
            "10240 00:00:01 [kworker/0:1]",
        ]
        .join("\n"),
    );
    let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Google Chrome",
            "Google Chrome",
            "firefox-esr",
            "[kworker/0:1]"
        ]
    );
    let cpu: Vec<Option<i64>> = rows.iter().map(|r| r.cpu_sec).collect();
    assert_eq!(cpu, [Some(600), Some(3600), Some(176_400), Some(1)]);
    let g = &aggregate_procs(&rows, 10)[0];
    // toMatchObject: name, count, cpuSec
    assert_eq!(g.name, "Google Chrome");
    assert_eq!(g.count, 2);
    assert_eq!(g.cpu_sec, Some(4200));
}

#[test]
fn ts_system_profile_parse_cpu_time_reads_dd_hh_mm_ss_xx_junk_is_null() {
    assert_eq!(parse_cpu_time("0:05.40"), Some(5));
    assert_eq!(parse_cpu_time("12:34"), Some(754));
    assert_eq!(parse_cpu_time("01:02:03"), Some(3723));
    assert_eq!(parse_cpu_time("3-00:00:00"), Some(259_200));
    assert_eq!(parse_cpu_time("abc"), None);
}

#[test]
fn ts_system_profile_unix_names_never_leak_argv_secrets_in_flags_odd_bracket_names() {
    let rows = parse_unix_processes(
        "1024 0:01 /usr/bin/tool --token=sk-SECRET --out=x.app\n1024 0:01 [kworker --pass=1]\n1024 0:01 /usr/bin/x --cfg=/a/Evil.app/y\n1024 0:01 /usr/bin/tool secretpos foo.app/z",
    );
    let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["tool", "[kworker", "x", "tool"]);
    // TS checks JSON.stringify(rows); the Debug form carries every field the same way.
    let text = format!("{rows:?}");
    for leaked in ["secretpos", "SECRET", "pass"] {
        assert!(!text.contains(leaked), "{leaked}");
    }
}

#[test]
fn ts_system_profile_aggregate_procs_groups_by_name_sums_sorts_by_memory_and_caps() {
    let g = aggregate_procs(
        &[
            row("chrome", 500, Some(120)),
            row("chrome", 300, Some(60)),
            row("Code", 900, None),
        ],
        2,
    );
    let names: Vec<&str> = g.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(names, ["Code", "chrome"]);
    assert_eq!(
        g[1],
        ProcGroup {
            name: "chrome".into(),
            count: 2,
            mem_mb: 800,
            cpu_sec: Some(180),
        }
    );
}

#[test]
fn ts_system_profile_top_processes_uses_a_fixed_argv_per_platform_and_fails_quiet_to() {
    let env = HashMap::new();
    let mut seen: Vec<String> = Vec::new();
    let win = top_processes(
        "win32",
        &env,
        |argv| {
            seen = argv.to_vec();
            Ok(json!([{ "ProcessName": "x", "WorkingSet64": MIB }]).to_string())
        },
        10,
    );
    // P-SEC.SPAWNPATH1: never a bare name a working folder could supply
    assert_eq!(seen[0], powershell_exe(&env));
    assert!(seen.iter().any(|a| a == "-NoProfile"));
    assert_eq!(win.len(), 1);
    let unix = top_processes(
        "linux",
        &env,
        |argv| {
            seen = argv.to_vec();
            Ok("1024 0:01 node".to_string())
        },
        10,
    );
    assert_eq!(seen[0], "ps");
    assert!(seen.join(" ").contains("command="));
    assert_eq!(unix[0].name, "node");
    let denied = top_processes("win32", &env, |_| Err(io::Error::other("denied")), 10);
    assert_eq!(denied, []);
}
