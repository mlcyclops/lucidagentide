// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Ports of desktop/update_progress.test.ts plus characterization tests.
#![expect(
    missing_docs,
    clippy::as_conversions,
    clippy::cast_lossless,
    clippy::many_single_char_names,
    reason = "test file: lints not enforced on tests"
)]
use lucid_workspace::update_progress::UpdatePhase::{Download, Ready, Verify};
use lucid_workspace::update_progress::*;

const W: Weights = Weights {
    download: 900.0,
    verify: 100.0,
    ready: 0.0,
};

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 0.5e-5, "{a} vs {b}");
}

// ---- weights ----

#[test]
fn ts_update_progress_phases_weigh_by_work_units() {
    let mut p = UpdateProgress::new(W, 0.0);
    close(p.report(Download, 450.0, 900.0, 100.0, 0.0).fraction, 0.45);
    close(p.report(Download, 900.0, 900.0, 200.0, 0.0).fraction, 0.9);
    close(p.report(Verify, 50.0, 100.0, 300.0, 0.0).fraction, 0.95);
}

#[test]
fn ts_update_progress_the_download_total_from_electron_updater_replaces_the_download_weight() {
    let mut p = UpdateProgress::new(
        Weights {
            download: 1.0,
            verify: 100.0,
            ready: 0.0,
        },
        0.0,
    );
    close(
        p.report(Download, 150.0, 300.0, 100.0, 0.0).fraction,
        150.0 / 400.0,
    );
}

#[test]
fn ts_update_progress_ready_is_full() {
    let mut p = UpdateProgress::new(W, 0.0);
    p.report(Download, 10.0, 900.0, 100.0, 0.0);
    let v = p.report(Ready, 0.0, 0.0, 200.0, 0.0);
    assert_eq!(v.phase, Ready);
    assert_eq!(v.fraction, 1.0);
}

#[test]
fn ts_update_progress_fraction_stays_inside_0_1() {
    let mut p = UpdateProgress::new(W, 0.0);
    assert_eq!(p.report(Download, 0.0, 900.0, 0.0, 0.0).fraction, 0.0);
    assert!(p.report(Download, 5000.0, 900.0, 10.0, 0.0).fraction <= 1.0);
}

// ---- the bar never decreases ----

fn monotonic(views: &[ProgressView]) {
    for i in 1..views.len() {
        assert!(views[i].fraction >= views[i - 1].fraction, "step {i}");
    }
}

#[test]
fn ts_update_progress_under_a_rate_collapse() {
    let mut p = UpdateProgress::new(W, 0.0);
    let mut views = vec![];
    let mut done = 0.0;
    for t in 1..=10 {
        done += 60.0;
        views.push(p.report(Download, done, 900.0, t as f64 * 1000.0, 0.0));
    }
    for t in 11..=40 {
        done += 1.0;
        views.push(p.report(Download, done, 900.0, t as f64 * 1000.0, 0.0));
    }
    monotonic(&views);
    close(views.last().unwrap().fraction, 630.0 / 1000.0);
}

#[test]
fn ts_update_progress_under_a_phase_restart_done_goes_back_to_zero() {
    let mut p = UpdateProgress::new(W, 0.0);
    let a = p.report(Download, 900.0, 900.0, 1000.0, 0.0);
    let b = p.report(Verify, 80.0, 100.0, 2000.0, 0.0);
    let c = p.report(Verify, 0.0, 100.0, 3000.0, 0.0);
    let d = p.report(Verify, 40.0, 100.0, 4000.0, 0.0);
    assert!(b.fraction > a.fraction);
    assert!(c.fraction >= b.fraction);
    assert!(d.fraction >= c.fraction);
    close(p.report(Verify, 100.0, 100.0, 5000.0, 0.0).fraction, 1.0);
}

#[test]
fn ts_update_progress_when_the_download_restarts_from_zero() {
    let mut p = UpdateProgress::new(W, 0.0);
    let a = p.report(Download, 600.0, 900.0, 1000.0, 0.0);
    let b = p.report(Download, 0.0, 900.0, 2000.0, 0.0);
    assert!(b.fraction >= a.fraction);
}

#[test]
fn ts_update_progress_when_the_download_total_grows() {
    let mut p = UpdateProgress::new(W, 0.0);
    let a = p.report(Download, 450.0, 900.0, 1000.0, 0.0);
    let b = p.report(Download, 460.0, 9000.0, 2000.0, 0.0);
    assert!(b.fraction >= a.fraction);
}

#[test]
fn ts_update_progress_when_an_earlier_phase_reports_after_a_later_one() {
    let mut p = UpdateProgress::new(W, 0.0);
    let a = p.report(Verify, 50.0, 100.0, 1000.0, 0.0);
    let b = p.report(Download, 100.0, 900.0, 2000.0, 0.0);
    assert!(b.fraction >= a.fraction);
}

// ---- ETA gating ----

#[test]
fn ts_update_progress_hidden_before_5_s_even_with_many_samples() {
    let mut p = UpdateProgress::new(W, 0.0);
    let mut v = None;
    for t in 1..=4 {
        v = Some(p.report(Download, t as f64 * 10.0, 900.0, t as f64 * 1000.0, 0.0));
    }
    let v = v.unwrap();
    assert_eq!(v.eta_ms, None);
    assert_eq!(v.eta, None);
}

#[test]
fn ts_update_progress_hidden_after_5_s_with_fewer_than_3_one_second_samples() {
    let mut p = UpdateProgress::new(W, 0.0);
    p.report(Download, 0.0, 900.0, 0.0, 0.0);
    assert_eq!(p.report(Download, 60.0, 900.0, 6000.0, 0.0).eta_ms, None);
    assert_eq!(p.report(Download, 65.0, 900.0, 6500.0, 0.0).eta_ms, None);
    assert_eq!(p.report(Download, 70.0, 900.0, 7000.0, 0.0).eta_ms, None);
    let v = p.report(Download, 80.0, 900.0, 8000.0, 0.0);
    assert!(v.eta_ms.is_some());
    assert!(v.eta.is_some());
}

#[test]
fn ts_update_progress_reports_inside_one_second_are_one_sample_not_three() {
    let mut p = UpdateProgress::new(W, 0.0);
    p.report(Download, 0.0, 900.0, 0.0, 0.0);
    p.report(Download, 10.0, 900.0, 5000.0, 0.0);
    p.report(Download, 11.0, 900.0, 5100.0, 0.0);
    p.report(Download, 12.0, 900.0, 5200.0, 0.0);
    assert_eq!(p.report(Download, 13.0, 900.0, 5300.0, 0.0).eta_ms, None);
}

#[test]
fn ts_update_progress_shown_at_5_s_with_3_samples_near_remaining_rate_on_a_steady_rate() {
    let mut p = UpdateProgress::new(
        Weights {
            download: 10_000.0,
            verify: 0.0,
            ready: 0.0,
        },
        0.0,
    );
    let mut v = None;
    for t in 0..=6 {
        v = Some(p.report(Download, t as f64 * 100.0, 10_000.0, t as f64 * 1000.0, 0.0));
    }
    let v = v.unwrap();
    let eta = v.eta_ms.expect("eta shown");
    let expected = ((10_000.0 - 600.0) / 100.0) * 1000.0;
    assert!(eta > expected * 0.8 && eta < expected * 1.2, "{eta}");
    assert_eq!(v.eta.unwrap(), eta_text(eta));
}

#[test]
fn ts_update_progress_a_busy_cpu_widens_the_estimate_to_the_slower_rate() {
    let run = |busy: f64| {
        let mut p = UpdateProgress::new(
            Weights {
                download: 100_000.0,
                verify: 0.0,
                ready: 0.0,
            },
            0.0,
        );
        let mut done = 0.0;
        let mut v = None;
        for t in 0..=10 {
            done += 1000.0;
            v = Some(p.report(Download, done, 100_000.0, t as f64 * 1000.0, busy));
        }
        for t in 11..=13 {
            done += 100.0;
            v = Some(p.report(Download, done, 100_000.0, t as f64 * 1000.0, busy));
        }
        v.unwrap().eta_ms.expect("eta shown")
    };
    let idle = run(0.0);
    let busy = run(0.95);
    assert!(busy > idle);
    assert!(busy > ((100_000.0 - 11_300.0) / 100.0) * 1000.0 * 0.8);
}

// ---- rounding ----

macro_rules! eta_rows {
    ($($name:ident: $ms:expr => $text:expr),* $(,)?) => { $(
        #[test]
        fn $name() { assert_eq!(eta_text($ms), $text); }
    )* };
}
eta_rows! {
    ts_update_progress_0_ms_reads_under_a_minute: 0.0 => "under a minute",
    ts_update_progress_1000_ms_reads_under_a_minute: 1_000.0 => "under a minute",
    ts_update_progress_30000_ms_reads_under_a_minute: 30_000.0 => "under a minute",
    ts_update_progress_59000_ms_reads_under_a_minute: 59_000.0 => "under a minute",
    ts_update_progress_170000_ms_reads_about_3_min: 170_000.0 => "about 3 min",
    ts_update_progress_180000_ms_reads_about_3_min: 180_000.0 => "about 3 min",
    ts_update_progress_190000_ms_reads_about_3_min: 190_000.0 => "about 3 min",
    ts_update_progress_600000_ms_reads_about_10_min: 600_000.0 => "about 10 min",
}

#[test]
fn ts_update_progress_never_a_raw_seconds_count_and_never_an_em_dash() {
    for ms in [0.0, 59_999.0, 61_000.0, 3_600_000.0] {
        let t = eta_text(ms);
        assert!(!t.contains('\u{2014}'));
        assert!(
            !t.split(|c: char| !c.is_alphanumeric())
                .any(|w| w == "s" || w == "sec"),
            "{t}"
        );
    }
}

// ---- cpuBusy ----

fn cpu(user: f64, sys: f64, idle: f64) -> CpuTimes {
    CpuTimes {
        user,
        nice: 0.0,
        sys,
        idle,
        irq: 0.0,
    }
}

#[test]
fn ts_update_progress_all_idle_reads_0_no_idle_reads_1() {
    assert_eq!(
        cpu_busy(&[cpu(0.0, 0.0, 0.0)], &[cpu(0.0, 0.0, 1000.0)]),
        0.0
    );
    assert_eq!(
        cpu_busy(&[cpu(0.0, 0.0, 0.0)], &[cpu(800.0, 200.0, 0.0)]),
        1.0
    );
}

#[test]
fn ts_update_progress_averages_across_cpus() {
    close(
        cpu_busy(
            &[cpu(0.0, 0.0, 0.0), cpu(0.0, 0.0, 0.0)],
            &[cpu(1000.0, 0.0, 0.0), cpu(0.0, 0.0, 1000.0)],
        ),
        0.5,
    );
}

#[test]
fn ts_update_progress_uses_the_delta_not_the_totals_since_boot() {
    assert_eq!(
        cpu_busy(&[cpu(10_000.0, 0.0, 0.0)], &[cpu(10_000.0, 0.0, 1000.0)]),
        0.0
    );
}

#[test]
fn ts_update_progress_no_elapsed_time_reads_0() {
    assert_eq!(cpu_busy(&[cpu(5.0, 5.0, 5.0)], &[cpu(5.0, 5.0, 5.0)]), 0.0);
}

// ---- characterization ----

#[test]
fn char_update_progress_ready_phase_never_uses_a_weight_and_first_view_has_no_eta() {
    let mut p = UpdateProgress::new(W, 0.0);
    let v = p.report(Ready, 5.0, 77.0, 0.0, 0.0);
    assert_eq!((v.fraction, v.eta_ms), (1.0, None)); // total>0 sets weights[ready]=77 but ready is always 1
}

#[test]
fn char_update_progress_zero_total_keeps_old_weight_and_negative_done_clamps() {
    let mut p = UpdateProgress::new(W, 0.0);
    assert_eq!(p.report(Download, -50.0, 0.0, 0.0, 0.0).fraction, 0.0);
    close(p.report(Download, 90.0, 0.0, 1.0, 0.0).fraction, 0.09);
}

#[test]
fn char_update_progress_all_zero_weights_leave_fraction_one() {
    // sum == 0: `computed` stays 1, so the bar jumps to full.
    let mut p = UpdateProgress::new(
        Weights {
            download: 0.0,
            verify: 0.0,
            ready: 0.0,
        },
        0.0,
    );
    assert_eq!(p.report(Download, 0.0, 0.0, 0.0, 0.0).fraction, 1.0);
}

#[test]
fn char_update_progress_eta_hidden_at_full_and_gate_counts_from_start_ms() {
    let mut p = UpdateProgress::new(
        Weights {
            download: 1000.0,
            verify: 0.0,
            ready: 0.0,
        },
        100_000.0,
    );
    p.report(Download, 0.0, 1000.0, 100_000.0, 0.0);
    for t in 1..=3 {
        p.report(
            Download,
            t as f64 * 10.0,
            1000.0,
            100_000.0 + t as f64 * 1000.0,
            0.0,
        );
    }
    assert_eq!(
        p.report(Download, 40.0, 1000.0, 104_000.0, 0.0).eta_ms,
        None
    ); // 4 s since start
    assert!(
        p.report(Download, 50.0, 1000.0, 105_000.0, 0.0)
            .eta_ms
            .is_some()
    ); // exactly 5 s
    assert_eq!(
        p.report(Download, 1000.0, 1000.0, 106_000.0, 0.0).eta_ms,
        None
    ); // full
}

#[test]
fn char_update_progress_stalled_rate_gives_no_eta() {
    let mut p = UpdateProgress::new(W, 0.0);
    for t in 0..=8 {
        let v = p.report(Download, 100.0, 900.0, t as f64 * 1000.0, 0.0);
        if t >= 5 {
            assert_eq!(v.eta_ms, None, "t={t}");
        }
    }
}

#[test]
fn char_update_progress_busy_threshold_is_inclusive_at_0_75() {
    let run = |busy: f64| {
        let mut p = UpdateProgress::new(
            Weights {
                download: 100_000.0,
                verify: 0.0,
                ready: 0.0,
            },
            0.0,
        );
        let mut done = 0.0;
        let mut v = None;
        for t in 0..=10 {
            done += 1000.0;
            v = Some(p.report(Download, done, 100_000.0, t as f64 * 1000.0, busy));
        }
        for t in 11..=13 {
            done += 100.0;
            v = Some(p.report(Download, done, 100_000.0, t as f64 * 1000.0, busy));
        }
        v.unwrap().eta_ms.unwrap()
    };
    assert_eq!(run(0.75), run(1.0));
    assert!(run(0.7499) < run(0.75));
}

#[test]
fn char_update_progress_eta_text_boundaries() {
    assert_eq!(eta_text(59_999.0), "under a minute");
    assert_eq!(eta_text(60_000.0), "about 1 min");
    assert_eq!(eta_text(89_999.0), "about 1 min");
    assert_eq!(eta_text(90_000.0), "about 2 min"); // Math.round(1.5)
    assert_eq!(eta_text(-5.0), "under a minute");
}

#[test]
fn char_update_progress_cpu_busy_edges() {
    assert_eq!(cpu_busy(&[], &[]), 0.0);
    // next has an extra CPU with no prev: it contributes 0 but still counts in the divisor.
    close(
        cpu_busy(
            &[cpu(0.0, 0.0, 0.0)],
            &[cpu(1000.0, 0.0, 0.0), cpu(1000.0, 0.0, 0.0)],
        ),
        0.5,
    );
    // a counter that went backwards (negative total) is skipped, result clamped to 0..=1
    assert_eq!(
        cpu_busy(&[cpu(500.0, 0.0, 0.0)], &[cpu(100.0, 0.0, 0.0)]),
        0.0
    );
    // nice and irq count toward the total
    let a = CpuTimes {
        user: 0.0,
        nice: 0.0,
        sys: 0.0,
        idle: 0.0,
        irq: 0.0,
    };
    let b = CpuTimes {
        user: 0.0,
        nice: 250.0,
        sys: 0.0,
        idle: 500.0,
        irq: 250.0,
    };
    close(cpu_busy(&[a], &[b]), 0.5);
}

// ---- characterization: JS number formatting (verified with bun against desktop/update_progress.ts) ----

#[test]
fn char_update_progress_eta_text_uses_js_exponent_and_infinity_formatting() {
    use lucid_workspace::update_progress::eta_text;
    assert_eq!(eta_text(1e27), "about 1.6666666666666666e+22 min");
    assert_eq!(eta_text(1e30), "about 1.6666666666666667e+25 min");
    assert_eq!(eta_text(1e300), "about 1.6666666666666668e+295 min");
    assert_eq!(eta_text(6e26), "about 1e+22 min");
    assert_eq!(eta_text(f64::INFINITY), "about Infinity min");
}
