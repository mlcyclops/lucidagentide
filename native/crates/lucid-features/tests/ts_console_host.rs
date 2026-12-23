// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/console_host.test.ts` (P-BROWSER.4, ADR-0415). The branches of the Windows sequence are
//! tested against a fake console inside `src/console_host.rs`.

use lucid_features::console_host::{
    ConsoleEvidence, agent_spawn_windows_hide, ensure_hidden_console, has_console_window,
    omp_windows_hide, should_allocate_console,
};

const WINDOWS: ConsoleEvidence = ConsoleEvidence {
    windows: true,
    console_window: false,
    stdio_is_terminal: false,
};
const ELSEWHERE: ConsoleEvidence = ConsoleEvidence {
    windows: false,
    ..WINDOWS
};

#[test]
fn ts_hide_windows_with_a_console_window_attaches_the_child() {
    assert!(!agent_spawn_windows_hide(ConsoleEvidence {
        console_window: true,
        ..WINDOWS
    }));
}

#[test]
fn ts_hide_windows_without_one_hides() {
    assert!(agent_spawn_windows_hide(WINDOWS));
}

#[test]
fn ts_hide_elsewhere_keeps_the_value_every_spawn_used() {
    assert!(agent_spawn_windows_hide(ELSEWHERE));
    assert!(agent_spawn_windows_hide(ConsoleEvidence {
        console_window: true,
        ..ELSEWHERE
    }));
}

#[test]
fn ts_allocate_only_a_windowless_windows_engine() {
    assert!(should_allocate_console(WINDOWS));
    assert!(!should_allocate_console(ConsoleEvidence {
        console_window: true,
        ..WINDOWS
    }));
}

#[test]
fn ts_allocate_never_detaches_a_terminal_run() {
    assert!(!should_allocate_console(ConsoleEvidence {
        stdio_is_terminal: true,
        ..WINDOWS
    }));
}

#[test]
fn ts_allocate_never_off_windows() {
    assert!(!should_allocate_console(ELSEWHERE));
}

#[test]
fn ts_ensure_never_shows_a_window_and_is_idempotent() {
    let first = ensure_hidden_console();
    assert!(first.hidden);
    let second = ensure_hidden_console();
    assert!(second.hidden && !second.allocated);
    if !cfg!(windows) {
        assert!(!first.window && !has_console_window() && omp_windows_hide());
        assert_eq!(first.reason.as_deref(), Some("not windows"));
    }
}
