// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The inspector (Memory tab, metric tiles) and the status bar's meters, driven through the whole
//! window against a fake engine.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use egui::accesskit::Role;
use egui::{Key, Modifiers, Vec2, ViewportId};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::{Engine, EngineCall, EngineError, EngineReply};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;
use serde_json::{Value, json};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
/// 2026-12-22 12:00:00 UTC, the pinned wall clock.
const NOW: i64 = 1_797_940_800_000;
const HOUR: i64 = 3_600_000;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Answers by path from a table; a path in `silent` is never answered, one not in the table is
/// refused.
#[derive(Default, Clone)]
struct Fake {
    data: Arc<Mutex<HashMap<String, Value>>>,
    silent: Arc<Mutex<Vec<String>>>,
    calls: Arc<Mutex<Vec<EngineCall>>>,
    held: Arc<Mutex<Vec<(String, EngineReply)>>>,
}

impl fmt::Debug for Fake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fake").finish_non_exhaustive()
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let path = call.path.clone();
        lock(&self.calls).push(call);
        if lock(&self.silent).contains(&path) {
            lock(&self.held).push((path, reply));
            return;
        }
        match lock(&self.data).get(&path) {
            Some(d) => reply(Ok(json!({ "ok": true, "data": d }).to_string())),
            None => reply(Err(EngineError::Failed("refused".into()))),
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

impl Fake {
    fn set(&self, path: &str, data: Value) {
        lock(&self.data).insert(path.to_owned(), data);
    }

    fn count(&self, path: &str) -> usize {
        lock(&self.calls).iter().filter(|c| c.path == path).count()
    }

    /// Answers the oldest held call to `path`.
    fn answer(&self, path: &str, data: &Value) {
        let mut held = lock(&self.held);
        let at = held
            .iter()
            .position(|(p, _)| p == path)
            .expect("a held call");
        let (_, reply) = held.remove(at);
        drop(held);
        reply(Ok(json!({ "ok": true, "data": data }).to_string()));
    }
}

fn memory() -> Value {
    json!({
        "session": {
            "path": "/s.jsonl", "model": "claude-opus-5-5", "turns": 4, "window": 200_000,
            "current": 50_000, "peak": 80_000, "prompts": [10_000, 30_000, 80_000, 50_000],
            "cache": { "read": 900_000, "write": 40_000, "fresh": 60_000, "hit": 0.9 },
            "cost": 1.25, "started": "2026-12-22T10:00:00Z"
        },
        "compaction": { "strategy": "summarize", "threshold": "85%" },
        "budgets": [{ "label": "Claude 5-hour", "used": 0.4, "status": "allowed", "resetsAt": NOW + 2 * HOUR }],
        "harness": {
            "counts": { "working": 3, "archive": 2, "entities": 1, "facts": 1 },
            "layers": [{ "layer": "working", "rows": "3", "detail": "this session" }],
            "facts": [{ "entity": "repo", "statement": "uses Rust", "trust_label": "trusted" }],
            "gate": { "promoted": 5, "blocked": 1 }
        },
        "aiLoc": {
            "totals": { "added": 1200, "removed": 30, "edits": 9, "models": 1, "repos": 1 },
            "byModel": [{ "model": "anthropic/claude-opus-5-5", "added": 1200, "removed": 30, "edits": 9 }],
            "rows": [{ "model": "anthropic/claude-opus-5-5", "repo": "C:\\work\\lucid", "identity": "box",
                       "identitySource": "workstation", "edits": 9, "added": 1200, "removed": 30 }],
            "identities": ["box"], "generatedAt": "2026-12-22T12:00:00Z"
        }
    })
}

fn split(n: f64) -> Value {
    json!({ "input": n, "output": n, "cacheRead": n, "cacheWrite": n, "total": n })
}

fn ledger() -> Value {
    let model = |name: &str, cost: f64| {
        json!({ "model": name, "provider": "anthropic", "source": "subscription", "sessions": 2,
                "turns": 12, "tokens": split(1_500_000.0), "cost": split(cost), "savings": 3.0,
                "cacheHitRate": 0.8 })
    };
    json!({
        "models": [model("anthropic/claude-opus-5-5", 4.0), model("openai/gpt-6", 1.0)],
        "totals": { "sessions": 3, "turns": 24, "tokens": 3_000_000.0, "cost": 5.0, "savings": 6.0, "cacheHitRate": 0.8 },
        "bySource": { "subscription": { "cost": 5.0, "tokens": 3_000_000.0 }, "local": { "cost": 0.0, "tokens": 0.0 } },
        "files": 3, "truncated": true, "generatedAt": "2026-12-22T12:00:00Z"
    })
}

fn code(added: u64, counted_at: Option<&str>) -> Value {
    json!({
        "workspaces": [], "totals": { "added": added, "deleted": 7, "files": counted_at.map_or(0, |_| 3) },
        "month": "2026-12", "daysInMonth": 31, "countedAt": counted_at
    })
}

fn window(label: &str, percent: f64, level: &str) -> Value {
    json!({ "id": label, "label": label, "percent": percent, "resetsAt": NOW + 2 * HOUR + 14 * 60_000,
            "expired": false, "level": level, "limit": 1000.0, "remaining": 180.0 })
}

fn provider(name: &str, percent: Option<f64>, level: &str) -> Value {
    let windows: Vec<Value> = percent
        .map(|p| window("5-hour", p, level))
        .into_iter()
        .collect();
    json!({ "key": name, "provider": name, "name": name, "auth": "subscription", "model": "m",
            "observedAt": NOW - 4 * 60_000, "ageMs": 240_000.0, "stale": false, "level": level,
            "peak": windows.first(), "windows": windows })
}

fn full() -> Fake {
    let f = Fake::default();
    f.set("/api/memory", memory());
    f.set("/api/security", json!({ "findings": [{ "n": 2 }], "quarantine": [{}], "approvals": [], "live": { "quarantined": [] } }));
    f.set("/api/usage", ledger());
    f.set("/api/code-activity", code(0, None));
    f.set(
        "/api/code-activity?count=1",
        code(4200, Some("2026-12-22T11:00:00Z")),
    );
    f.set(
        "/api/usage/limits",
        json!({ "providers": [], "level": "unknown" }),
    );
    f.set("/api/budget", json!([{ "label": "Claude 5-hour", "used": 0.4, "status": "allowed", "resetsAt": NOW + 2 * HOUR }]));
    f.set("/api/auth", json!({ "majors": [{ "id": "anthropic", "keySet": true, "last4": "abcd" }], "others": [], "gateway": [] }));
    f.set("/api/ratelimits", json!({ "enabled": false, "limits": [] }));
    f.set(
        "/api/ratelimits?force=1",
        json!({ "enabled": false, "limits": [] }),
    );
    f
}

fn harness(engine: &Fake, theme: &str, size: Vec2) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(engine.clone()));
    shell.set_theme(theme);
    shell.pin_clock(NOW);
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(0.25)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run_steps(8);
    h
}

fn dark(engine: &Fake) -> Harness<'static, Shell> {
    harness(engine, "lucid-dark", WIDE)
}

fn press(h: &mut Harness<'static, Shell>, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_steps(4);
}

/// The Memory tab, through its rail entry.
fn open_memory(h: &mut Harness<'static, Shell>) {
    press(h, "Memory & context");
}

fn has(h: &Harness<'static, Shell>, part: &str) -> bool {
    h.query_all_by_label_contains(part).next().is_some()
}

#[test]
fn the_rail_tiles_read_the_session_and_count_lines_only_on_a_press() {
    let engine = full();
    let mut h = dark(&engine);
    for tile in [
        "savings: 90%",
        "avg/turn: 12.5k",
        "context: 50.0k",
        "turns: 4",
        "lines: count",
        "findings: 2",
        "quarantined: 1",
    ] {
        h.get_by_label(tile);
    }
    assert_eq!(
        engine.count("/api/code-activity?count=1"),
        0,
        "git waits for a press"
    );
    assert_eq!(
        engine.count("/api/usage"),
        0,
        "the ledger is not read while closed"
    );
    assert_eq!(engine.count("/api/ratelimits"), 0, "nor the probe");
    press(&mut h, "lines: count");
    assert_eq!(engine.count("/api/code-activity?count=1"), 1);
    h.get_by_label("lines: +4.2k");
    let report = audit_harness(&h);
    assert!(report.is_clean(), "rail: {report:?}");
}

#[test]
fn a_count_that_is_out_reads_dots_and_a_failed_one_says_so() {
    let engine = full();
    lock(&engine.silent).push("/api/code-activity?count=1".to_owned());
    let mut h = dark(&engine);
    press(&mut h, "lines: count");
    h.get_by_label("lines: ...");
    press(&mut h, "lines: ...");
    assert_eq!(
        engine.count("/api/code-activity?count=1"),
        1,
        "one count at a time"
    );
    // Thirty seconds without an answer.
    let said = (0..160).any(|_| {
        h.run_steps(1);
        has(&h, "Lines not counted")
    });
    assert!(said, "the failed count is said");
    h.get_by_label("lines: count");
}

#[test]
fn no_answer_reads_unknown_never_zero() {
    let engine = Fake::default();
    let mut h = dark(&engine);
    for tile in [
        "savings: ?",
        "context: ?",
        "turns: ?",
        "findings: ?",
        "quarantined: ?",
    ] {
        h.get_by_label(tile);
    }
    open_memory(&mut h);
    assert!(has(
        &h,
        "The engine did not answer. Memory will be read again."
    ));
}

#[test]
fn the_memory_tab_loads_behind_a_skeleton_then_shows_every_part() {
    let engine = full();
    lock(&engine.silent).extend(["/api/memory".to_owned(), "/api/usage".to_owned()]);
    let mut h = dark(&engine);
    open_memory(&mut h);
    h.get_by_label("Loading");
    engine.answer("/api/memory", &memory());
    engine.answer("/api/usage", &ledger());
    lock(&engine.silent).clear();
    h.run_steps(20);
    for said in [
        "spend · all models",
        "$5.00",
        "55% off full price",
        "showing the 3 most recent sessions",
        "AI-authored code",
        "current: 25% 50.0k / 200.0k",
        "peak: 40% 80.0k / 200.0k",
        "cached input: 90%",
        "cached 900.0k",
    ] {
        assert!(has(&h, said), "{said}");
    }
    // Context and cache are open from the start, the rest folded.
    assert!(!has(&h, "summarize"));
    press(&mut h, "Compaction policy, keeps context bounded");
    assert!(has(&h, "summarize"));
    press(&mut h, "Cost & savings ledger, 1 more models");
    assert!(has(&h, "gpt-6"));
    let report = audit_harness(&h);
    assert!(report.is_clean(), "memory: {report:?}");
}

#[test]
fn the_palette_entry_opens_the_ai_code_ledger() {
    let engine = full();
    let mut h = dark(&engine);
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run_steps(3);
    h.get_by_label("Command palette search")
        .type_text("AI-authored");
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(12);
    for said in [
        "added +1.2k",
        "1 model · 1 repo",
        "attributed to box",
        "lucid",
        "box (workstation)",
    ] {
        assert!(has(&h, said), "{said}");
    }
}

#[test]
fn an_empty_ledger_and_no_session_say_so() {
    let engine = full();
    engine.set("/api/memory", json!({ "session": null, "compaction": null, "budgets": [], "harness": null, "aiLoc": null }));
    let mut none = ledger();
    none["models"] = json!([]);
    engine.set("/api/usage", none);
    let mut h = dark(&engine);
    open_memory(&mut h);
    assert!(has(&h, "No omp session transcript yet"));
    assert!(has(&h, "No harness memory yet"));
    press(&mut h, "AI-authored code, none yet");
    assert!(has(&h, "No AI-authored lines recorded yet"));
}

#[test]
fn one_part_that_cannot_be_read_is_not_an_empty_one() {
    let engine = full();
    let mut bad = memory();
    bad["harness"] = json!({ "layers": 3 });
    engine.set("/api/memory", bad);
    let mut h = dark(&engine);
    open_memory(&mut h);
    assert!(has(&h, "memory layers this version cannot read"));
    assert!(!has(&h, "No harness memory yet"));
    assert!(has(&h, "current: 25%"), "the rest still shows");
}

#[test]
fn a_budget_over_ninety_percent_toasts_once() {
    let engine = full();
    let over = json!([{ "label": "Claude 5-hour", "used": 0.93, "status": "allowed_warning", "resetsAt": NOW + 2 * HOUR }]);
    engine.set("/api/budget", over.clone());
    let mut m = memory();
    m["budgets"] = over;
    engine.set("/api/memory", m);
    let mut h = dark(&engine);
    assert_eq!(
        h.query_all_by_label_contains("budget almost spent").count(),
        1
    );
    assert!(has(&h, "until it resets 2h 0m"));
    press(&mut h, "OK");
    h.run_steps(40);
    assert!(!has(&h, "budget almost spent"), "once per window");
}

#[test]
fn the_budget_pill_rereads_on_a_press_and_says_how_it_went() {
    let engine = full();
    let mut h = dark(&engine);
    let asked = engine.count("/api/budget");
    press(&mut h, "Claude 5-hour cached usage 40%");
    assert_eq!(engine.count("/api/budget"), asked + 1);
    assert!(has(&h, "Usage cache re-read"));
    lock(&engine.data).remove("/api/budget");
    press(&mut h, "Claude 5-hour cached usage 40%");
    assert!(has(&h, "Usage unavailable"));
}

#[test]
fn a_provider_without_an_api_key_gets_no_pill() {
    let engine = full();
    engine.set(
        "/api/auth",
        json!({ "majors": [{ "id": "anthropic", "keySet": false }], "others": [], "gateway": [] }),
    );
    let h = dark(&engine);
    assert!(!has(&h, "cached usage"));
}

fn metered() -> Fake {
    let engine = full();
    engine.set(
        "/api/usage/limits",
        json!({ "level": "warn", "providers": [
            provider("Claude", Some(99.5), "warn"), provider("Codex", None, "unknown"), provider("Grok", Some(1.0), "ok")
        ] }),
    );
    engine
}

#[test]
fn the_usage_meter_shows_two_providers_and_opens_by_keyboard() {
    let engine = metered();
    let mut h = dark(&engine);
    let name = "Provider usage, Near limit. Claude 99.5% · Codex not reported +1";
    assert!(!has(&h, "cached usage"), "the meter takes the pill's place");
    h.get_by_role_and_label(Role::Button, name).focus();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(6);
    for said in [
        "Claude is near its limit (5-hour 100%).",
        "99.5% used",
        "Resets in 2h 14m, Tue 2:14 PM",
        "180 of 1,000 left",
        "Last seen: 4m ago",
        "Account: not reported by the headers",
        "Lucid sends no extra requests",
    ] {
        assert!(has(&h, said), "{said}");
    }
    let asked = engine.count("/api/usage/limits");
    press(&mut h, "Refresh");
    assert_eq!(engine.count("/api/usage/limits"), asked + 1);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(!has(&h, "Lucid sends no extra requests"));
}

#[test]
fn the_meter_is_read_slower_while_the_window_is_minimized_and_at_once_on_return() {
    let engine = metered();
    let mut h = dark(&engine);
    let minimize = |h: &mut Harness<'static, Shell>, on: bool| {
        h.input_mut()
            .viewports
            .entry(ViewportId::ROOT)
            .or_default()
            .minimized = Some(on);
    };
    minimize(&mut h, true);
    h.run_steps(64);
    let hidden = engine.count("/api/usage/limits");
    h.run_steps(100);
    assert!(
        engine.count("/api/usage/limits") <= hidden + 1,
        "once a minute"
    );
    let (usage, mem) = (
        engine.count("/api/usage/limits"),
        engine.count("/api/memory"),
    );
    minimize(&mut h, false);
    h.run_steps(2);
    assert_eq!(engine.count("/api/usage/limits"), usage + 1);
    assert!(engine.count("/api/memory") > mem);
}

#[test]
fn the_live_probe_box_follows_the_engine_and_says_when_it_was_refused() {
    let engine = full();
    let mut h = dark(&engine);
    open_memory(&mut h);
    press(&mut h, "Provider budget, usage for your current model");
    h.get_by_role_and_label(Role::CheckBox, "Live API-key probe")
        .scroll_to_me();
    h.run_steps(12);
    lock(&engine.data).remove("/api/ratelimits");
    h.get_by_role_and_label(Role::CheckBox, "Live API-key probe")
        .click();
    h.run_steps(6);
    let posted = lock(&engine.calls)
        .iter()
        .find(|c| c.path == "/api/ratelimits" && c.body.is_some())
        .and_then(|c| c.body.clone());
    assert_eq!(posted.as_deref(), Some(r#"{"enabled":true}"#));
    assert!(has(&h, "Live probe not changed"));
}

#[test]
fn pictures() {
    let engine = metered();
    let mut shots = egui_kittest::SnapshotResults::new();
    for (theme, size, width) in [
        ("lucid-dark", WIDE, "wide"),
        ("lucid-light", WIDE, "wide"),
        ("lucid-dark", NARROW, "narrow"),
        ("lucid-light", NARROW, "narrow"),
    ] {
        let opts = SnapshotOptions::new().output_path(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../docs/parity/evidence"
        ));
        let mut h = harness(&engine, theme, size);
        shots.add(h.try_snapshot_options(format!("APPA-S03-after-{theme}-{width}"), &opts));
        open_memory(&mut h);
        h.run_steps(8);
        shots.add(h.try_snapshot_options(format!("APPC-S09-after-{theme}-{width}"), &opts));
        h.get_by_label_contains("Provider usage, ").click();
        h.run_steps(8);
        shots.add(h.try_snapshot_options(format!("CHAT-171-after-{theme}-{width}"), &opts));
    }
}
