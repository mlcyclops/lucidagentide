// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ported from `desktop/parent_watch.test.ts`: one #[test] per TS test, same order.

use std::collections::HashMap;

use lucid_base::parent_watch::{ParentWatch, parent_alive, parent_watch_config};

fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn pid_only(pid: &str) -> Option<ParentWatch> {
    parent_watch_config(&env(&[("LUCID_MAIN_PID", pid)]), 99)
}

fn interval(raw: &str) -> Option<u64> {
    parent_watch_config(
        &env(&[("LUCID_MAIN_PID", "7"), ("LUCID_PARENT_WATCH_MS", raw)]),
        99,
    )
    .map(|w| w.interval_ms)
}

fn errno(code: &str) -> impl FnOnce(u64) -> Result<(), Option<String>> {
    let code = code.to_string();
    move |_| Err(Some(code))
}

// describe: parentWatchConfig

#[test]
fn ts_parent_watch_watches_the_pid_main_handed_down_at_the_default_cadence() {
    assert_eq!(
        pid_only("4242"),
        Some(ParentWatch {
            pid: 4242,
            interval_ms: 2000,
        })
    );
}

#[test]
fn ts_parent_watch_a_standalone_engine_run_is_not_watched() {
    assert_eq!(parent_watch_config(&HashMap::new(), 99), None);
    assert_eq!(pid_only(""), None);
}

#[test]
fn ts_parent_watch_garbage_non_positive_and_self_pids_disable_the_watchdog_rather_than_guessing() {
    assert_eq!(pid_only("not-a-pid"), None);
    assert_eq!(pid_only("0"), None);
    assert_eq!(pid_only("-7"), None);
    assert_eq!(pid_only("12.5"), None);
    // inherited into the wrong process
    assert_eq!(pid_only("99"), None);
}

#[test]
fn ts_parent_watch_the_interval_override_is_clamped_so_no_setting_can_spin_or_sleep_forever() {
    assert_eq!(interval("250"), Some(250));
    assert_eq!(interval("1"), Some(100));
    assert_eq!(interval("900000"), Some(60_000));
    assert_eq!(interval("junk"), Some(2000));
}

// describe: parentAlive

#[test]
fn ts_parent_watch_a_signal_0_probe_that_returns_means_the_parent_is_up() {
    assert!(parent_alive(4242, |_| Ok(())));
}

#[test]
fn ts_parent_watch_esrch_and_only_esrch_means_the_parent_is_gone() {
    assert!(!parent_alive(4242, errno("ESRCH")));
}

#[test]
fn ts_parent_watch_eperm_means_alive_but_not_ours_an_engine_must_never_exit_on_someone_else_s_pid()
{
    assert!(parent_alive(4242, errno("EPERM")));
}

#[test]
fn ts_parent_watch_an_unrecognized_probe_failure_keeps_the_engine_running_fail_safe_not_fail_closed()
 {
    assert!(parent_alive(4242, errno("EINVAL")));
    // TS: throw new Error("no code at all")
    assert!(parent_alive(4242, |_| Err(None)));
}
