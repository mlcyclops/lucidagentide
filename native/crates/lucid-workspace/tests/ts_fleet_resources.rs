// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Ports of desktop/fleet_resources.test.ts.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
use lucid_base::system_profile::SystemSnapshot;
use lucid_workspace::fleet_resources::*;

fn snap(cpu_busy_pct: Option<u32>, mem_total_mb: u64, mem_free_mb: u64) -> SystemSnapshot {
    SystemSnapshot {
        cpu_model: "test".into(),
        cores: 8,
        speed_mhz: 4000,
        cpu_busy_pct,
        mem_total_mb,
        mem_free_mb,
    }
}

/// Readings `step_ms` apart, newest last.
fn series(values: &[(Option<u32>, Option<u32>)], step_ms: i64) -> Vec<PressureSample> {
    values
        .iter()
        .zip(0i64..)
        .map(|(&(cpu_pct, mem_pct), i)| PressureSample {
            at: i * step_ms,
            cpu_pct,
            mem_pct,
        })
        .collect()
}

fn hot_run(count: usize, pct: u32) -> Vec<PressureSample> {
    series(&vec![(Some(pct), Some(40)); count], 3_000)
}

fn sample(at: i64, cpu: u32) -> PressureSample {
    PressureSample {
        at,
        cpu_pct: Some(cpu),
        mem_pct: Some(40),
    }
}

fn cpu_hot(history: &[PressureSample]) -> i64 {
    hot_ms(history, PressureMetric::Cpu)
}

#[test]
fn ts_fleet_resources_the_policy_is_90_held_for_30s() {
    assert_eq!(FLEET_PRESSURE_PCT, 90);
    assert_eq!(FLEET_SUSTAIN_MS, 30_000);
}

#[test]
fn ts_fleet_resources_a_snapshot_becomes_a_reading_used_memory_as_a_percent_cpu_passed_through_nulls_preserved()
 {
    assert_eq!(mem_pct_of(&snap(Some(20), 16_000, 4_000)), Some(75));
    assert_eq!(mem_pct_of(&snap(Some(20), 0, 0)), None);
    assert_eq!(
        pressure_of(&snap(Some(44), 1_000, 100), 1234),
        PressureSample {
            at: 1234,
            cpu_pct: Some(44),
            mem_pct: Some(90)
        }
    );
    assert_eq!(pressure_of(&snap(None, 16_000, 10_000), 1).cpu_pct, None);
}

#[test]
fn ts_fleet_resources_hot_ms_measures_the_unbroken_streak_ending_at_the_newest_reading() {
    assert_eq!(cpu_hot(&[]), 0);
    assert_eq!(cpu_hot(&hot_run(1, 95)), 0);
    assert_eq!(cpu_hot(&hot_run(5, 95)), 12_000);
    assert_eq!(cpu_hot(&hot_run(11, 95)), 30_000);
    let mut cooled = hot_run(11, 95);
    cooled.push(sample(33_000, 10));
    assert_eq!(cpu_hot(&cooled), 0);
}

#[test]
fn ts_fleet_resources_a_cool_or_unknown_reading_breaks_the_streak_a_sampling_gap_is_never_counted_as_load()
 {
    let with_middle = |middle| {
        let values = [Some(99), Some(99), middle, Some(99), Some(99)].map(|c| (c, None));
        series(&values, 3_000)
    };
    assert_eq!(cpu_hot(&with_middle(Some(12))), 3_000);
    assert_eq!(cpu_hot(&with_middle(None)), 3_000);
}

#[test]
fn ts_fleet_resources_a_burst_admits_100_for_12_seconds_is_a_compile_not_a_siege() {
    let a = lane_admission(&hot_run(5, 100));
    assert!(a.ok);
    assert_eq!((a.cpu_hot_ms, a.cpu_pct), (12_000, Some(100)));
}

#[test]
fn ts_fleet_resources_30_unbroken_seconds_of_cpu_refuses_naming_the_percent_and_the_duration() {
    let a = lane_admission(&hot_run(11, 93));
    assert!(!a.ok);
    let reason = a.reason.expect("reason");
    for part in ["93%", "30s", "CPU"] {
        assert!(reason.contains(part), "{reason}");
    }
}

#[test]
fn ts_fleet_resources_30_unbroken_seconds_of_memory_refuses_and_memory_is_reported_before_cpu() {
    let a = lane_admission(&series(&[(Some(97), Some(96)); 11], 3_000));
    assert!(!a.ok);
    assert_eq!((a.mem_hot_ms, a.cpu_hot_ms), (30_000, 30_000));
    let reason = a.reason.expect("reason");
    assert!(
        reason.contains("memory") && reason.contains("96%"),
        "{reason}"
    );
}

#[test]
fn ts_fleet_resources_one_second_short_of_the_window_still_admits_the_line_is_a_duration_not_a_mood()
 {
    let almost = series(&[(Some(99), Some(40)); 11], 2_900);
    assert_eq!(cpu_hot(&almost), 29_000);
    assert!(lane_admission(&almost).ok);
}

#[test]
fn ts_fleet_resources_no_lane_ceiling_exists_the_verdict_is_a_function_of_pressure_alone() {
    let a = lane_admission(&series(&[(Some(30), Some(50)); 2], 3_000));
    assert!(a.ok);
    let json = serde_json::to_value(&a).expect("serializes");
    let mut keys: Vec<&String> = json.as_object().expect("object").keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "cpuHotMs",
            "cpuPct",
            "memHotMs",
            "memPct",
            "ok",
            "pressurePct",
            "sustainMs"
        ]
    );
}

#[test]
fn ts_fleet_resources_missing_evidence_fails_open_a_ux_guard_must_never_brick_the_fleet() {
    let empty = lane_admission(&[]);
    assert!(empty.ok);
    assert_eq!(empty.cpu_pct, None);
    assert!(lane_admission(&series(&[(None, None); 11], 3_000)).ok);
}

#[test]
fn ts_fleet_resources_the_window_keeps_twice_the_sustain_span_so_a_just_crossed_streak_is_still_measurable()
 {
    let mut h = Vec::new();
    for i in 0..=40 {
        push_sample(&mut h, sample(i * 3_000, 95));
    }
    assert_eq!(cpu_hot(&h), FLEET_SUSTAIN_MS * 2);
    assert!(!lane_admission(&h).ok);
    assert!(h.len() <= FLEET_HISTORY_MAX);
}

#[test]
fn ts_fleet_resources_a_clock_that_jumps_backward_resets_rather_than_inventing_a_streak() {
    let mut h = hot_run(11, 95);
    assert_eq!(cpu_hot(&h), 30_000);
    push_sample(&mut h, sample(1_000, 95));
    assert_eq!(cpu_hot(&h), 1_000);
    assert!(lane_admission(&h).ok);
}

#[test]
fn ts_fleet_resources_the_history_never_grows_without_bound() {
    let mut h = Vec::new();
    for i in 0..5_000 {
        push_sample(&mut h, sample(i * 10, 95));
    }
    assert!(h.len() <= FLEET_HISTORY_MAX);
}
