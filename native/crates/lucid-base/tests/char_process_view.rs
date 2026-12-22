// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Characterization tests for `desktop/process_view.ts` (the TS module has no tests).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use lucid_base::process_view::{ProcessKind, ProcessRegistry, ProcessView};

fn view(id: &str, kind: ProcessKind) -> ProcessView {
    ProcessView {
        id: id.to_string(),
        kind,
        label: format!("label {id}"),
        status: "running".to_string(),
        started_at: Some(1_700_000_000_000.0),
        last_activity_at: None,
        detail: String::new(),
    }
}

// ProcessKind::as_str

#[test]
fn char_process_view_kind_as_str_master_turn_is_hyphenated() {
    assert_eq!(ProcessKind::MasterTurn.as_str(), "master-turn");
}

#[test]
fn char_process_view_kind_as_str_covers_every_kind() {
    assert_eq!(ProcessKind::Lane.as_str(), "lane");
    assert_eq!(ProcessKind::Import.as_str(), "import");
    assert_eq!(ProcessKind::Browser.as_str(), "browser");
}

#[test]
fn char_process_view_kind_as_str_values_are_distinct() {
    let all = [
        ProcessKind::MasterTurn,
        ProcessKind::Lane,
        ProcessKind::Import,
        ProcessKind::Browser,
    ];
    let mut names: Vec<&str> = all.iter().map(|k| k.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), 4);
}

// browser_processes

#[test]
fn char_process_view_browser_processes_is_empty_before_any_source_is_registered() {
    assert_eq!(ProcessRegistry::new().browser_processes(), vec![]);
    assert_eq!(ProcessRegistry::default().browser_processes(), vec![]);
}

#[test]
fn char_process_view_browser_processes_returns_the_source_snapshot_in_order() {
    let mut r = ProcessRegistry::new();
    let items = vec![
        view("b1", ProcessKind::Browser),
        view("b2", ProcessKind::Browser),
    ];
    let snapshot = items.clone();
    r.set_browser_process_source(move || Ok(snapshot.clone()));
    assert_eq!(r.browser_processes(), items);
}

#[test]
fn char_process_view_browser_processes_swallows_a_failing_source() {
    let mut r = ProcessRegistry::new();
    r.set_browser_process_source(|| Err("browser control crashed".into()));
    assert_eq!(r.browser_processes(), vec![]);
}

#[test]
fn char_process_view_browser_processes_passes_an_empty_source_through() {
    let mut r = ProcessRegistry::new();
    r.set_browser_process_source(|| Ok(vec![]));
    assert_eq!(r.browser_processes(), vec![]);
}

#[test]
fn char_process_view_browser_processes_calls_the_source_on_every_read() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let mut r = ProcessRegistry::new();
    r.set_browser_process_source(move || {
        let n = counter.fetch_add(1, Ordering::SeqCst);
        Ok(vec![view(&format!("call{n}"), ProcessKind::Browser)])
    });
    assert_eq!(r.browser_processes()[0].id, "call0");
    assert_eq!(r.browser_processes()[0].id, "call1");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn char_process_view_browser_processes_keeps_every_field_verbatim() {
    let v = ProcessView {
        id: "s\u{00e9}ssion/\u{65e5}\u{672c}".to_string(),
        kind: ProcessKind::Lane,
        label: String::new(),
        status: "idle".to_string(),
        started_at: None,
        last_activity_at: Some(0.0),
        detail: "C:\\path\\to\nline two".to_string(),
    };
    let snapshot = v.clone();
    let mut r = ProcessRegistry::new();
    r.set_browser_process_source(move || Ok(vec![snapshot.clone()]));
    assert_eq!(r.browser_processes(), vec![v]);
}

// set_browser_process_source

#[test]
fn char_process_view_set_browser_process_source_replaces_the_previous_source() {
    let mut r = ProcessRegistry::new();
    r.set_browser_process_source(|| Ok(vec![view("old", ProcessKind::Browser)]));
    r.set_browser_process_source(|| Ok(vec![view("new", ProcessKind::Browser)]));
    let got = r.browser_processes();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].id, "new");
}

#[test]
fn char_process_view_set_browser_process_source_a_failing_source_can_be_replaced_by_a_working_one()
{
    let mut r = ProcessRegistry::new();
    r.set_browser_process_source(|| Err("down".into()));
    assert_eq!(r.browser_processes(), vec![]);
    r.set_browser_process_source(|| Ok(vec![view("up", ProcessKind::Import)]));
    assert_eq!(r.browser_processes(), vec![view("up", ProcessKind::Import)]);
}

#[test]
fn char_process_view_set_browser_process_source_registries_are_independent() {
    let mut a = ProcessRegistry::new();
    let b = ProcessRegistry::new();
    a.set_browser_process_source(|| Ok(vec![view("a", ProcessKind::MasterTurn)]));
    assert_eq!(a.browser_processes().len(), 1);
    assert_eq!(b.browser_processes(), vec![]);
}
