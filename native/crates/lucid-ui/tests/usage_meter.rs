// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The status bar's provider usage meter through the whole window, against a fake engine
//! (P-USAGE.1, ADR-0790).

mod lockdown_off;

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use egui::accesskit::Role;
use egui::epaint::Shape;
use egui::{Color32, Key, Vec2, ViewportId};
use egui_kittest::Harness;
use egui_kittest::kittest::NodeT;
use egui_kittest::kittest::Queryable;
use lucid_ui::areas::{Engine, EngineCall, EngineError, EngineReply};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme;
use serde_json::{Value, json};

const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
const TEXT: &str = "Claude 82% \u{b7} Codex 40%";
const NAME: &str = "Provider usage, Near limit. Claude 82%, Codex 40%";

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Answers `/api/usage/limits` with `view`, or fails it while there is none; refuses the rest.
#[derive(Debug, Default, Clone)]
struct Fake {
    view: Arc<Mutex<Option<Value>>>,
    reads: Arc<Mutex<usize>>,
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        if call.path != "/api/usage/limits" {
            return reply(Err(EngineError::Failed("refused".into())));
        }
        *lock(&self.reads) += 1;
        reply(match lock(&self.view).clone() {
            Some(d) => Ok(json!({ "ok": true, "data": d }).to_string()),
            None => Err(EngineError::Failed("down".into())),
        });
    }

    fn is_running(&self) -> bool {
        true
    }
}

impl Fake {
    fn answering(view: Value) -> Self {
        let f = Self::default();
        *lock(&f.view) = Some(view);
        f
    }

    fn set(&self, view: Option<Value>) {
        *lock(&self.view) = view;
    }

    fn reads(&self) -> usize {
        *lock(&self.reads)
    }
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("after 1970")
        .as_secs_f64()
        * 1000.0
}

fn window(label: &str, percent: Option<f64>, resets_at: Option<f64>, level: &str) -> Value {
    json!({ "id": label, "label": label, "percent": percent, "resetsAt": resets_at,
        "expired": false, "level": level, "limit": null, "remaining": null })
}

/// Claude near its 5-hour limit, Codex on an API key with a passed and an unreported window.
fn two_providers(claude: f64) -> Value {
    let now = now_ms();
    let five = window(
        "5-hour",
        Some(claude),
        Some(now + (2.0 * 3600.0 + 14.0 * 60.0 + 40.0) * 1000.0),
        "warn",
    );
    let week = window("7-day", Some(41.0), Some(now + 3.2 * 86_400_000.0), "ok");
    let mut counted = window("Requests", Some(40.0), Some(now + 90_000.0), "ok");
    counted["remaining"] = json!(12);
    counted["limit"] = json!(1000);
    let mut passed = window("Tokens", None, Some(now - 60_000.0), "unknown");
    passed["expired"] = json!(true);
    let silent = window("Input tokens", None, None, "unknown");
    json!({ "level": "warn", "providers": [
        { "key": "anthropic|subscription", "provider": "anthropic", "name": "Claude",
          "auth": "subscription", "model": "claude-opus-5-5", "observedAt": now, "ageMs": 0,
          "stale": false, "level": "warn", "peak": five, "windows": [five, week] },
        { "key": "openai-codex|api-key", "provider": "openai-codex", "name": "Codex",
          "auth": "api-key", "model": null, "observedAt": now, "ageMs": 0, "stale": false,
          "level": "ok", "peak": counted, "windows": [counted, passed, silent] },
    ] })
}

fn harness(engine: &Fake, theme_id: &str, step: f32) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(engine.clone()));
    shell.set_theme(theme_id);
    let mut h = Harness::builder()
        .with_size(NARROW)
        .with_step_dt(step)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run_steps(6);
    h
}

fn segment_there(h: &Harness<'_, Shell>) -> bool {
    h.query_all_by_role(Role::Button)
        .any(|n| format!("{n:?}").contains("Provider usage"))
}

fn click_segment(h: &mut Harness<'_, Shell>) {
    h.get_by_role_and_label(Role::Button, NAME).click();
    h.run_steps(4);
}

fn popover_open(h: &Harness<'_, Shell>) -> bool {
    h.query_by_label("Provider usage").is_some()
}

#[test]
fn there_is_no_segment_before_a_provider_reported() {
    for engine in [
        Fake::default(),
        Fake::answering(json!({ "providers": [], "level": "unknown" })),
    ] {
        let h = harness(&engine, "lucid-dark", 0.25);
        assert!(engine.reads() >= 1, "it asked");
        assert!(!segment_there(&h));
    }
}

#[test]
fn a_click_opens_every_window_of_every_provider() {
    let engine = Fake::answering(two_providers(82.0));
    let mut h = harness(&engine, "lucid-dark", 0.25);
    assert!(h.query_by_label(TEXT).is_some(), "the segment's text");
    assert!(!popover_open(&h));
    click_segment(&mut h);
    for said in [
        "Claude is near its limit (5-hour 82%).",
        "5-hour",
        "82% used",
        "7-day",
        "41% used",
        "Requests",
        "12 of 1,000 left",
        "Tokens",
        "reset since, not reported",
        "Input tokens",
        "Reset time not reported",
        "Subscription",
        "API key",
        "Near limit",
        "Below 80%",
        "claude-opus-5-5",
        "Read from the rate-limit headers of your own model calls; Lucid sends no extra requests. Turns amber at 80%.",
    ] {
        assert!(
            h.query_all_by_label(said).next().is_some(),
            "missing {said}"
        );
    }
    assert!(
        h.query_all_by_label_contains("Resets in 2h 14m, ")
            .next()
            .is_some()
    );
    assert_eq!(
        h.query_all_by_label("not reported by the headers").count(),
        2
    );
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{report:?}");
    click_segment(&mut h);
    assert!(!popover_open(&h), "the segment closes it again");
    click_segment(&mut h);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(!popover_open(&h));
}

#[test]
fn enter_on_the_focused_segment_opens_it_and_hovering_tells_who_was_seen_when() {
    let engine = Fake::answering(two_providers(82.0));
    let mut h = harness(&engine, "lucid-dark", 0.25);
    h.get_by_role_and_label(Role::Button, NAME).hover();
    h.run_steps(8);
    assert!(
        h.query_all_by_label_contains("Claude (Subscription): 5-hour 82%, seen just now. Codex (API key): Requests 40%, seen just now. Warning at 80%. Click for reset times.")
            .next()
            .is_some()
    );
    h.get_by_role_and_label(Role::Button, NAME).focus();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(popover_open(&h));
}

#[test]
fn refresh_reads_again_at_once() {
    let engine = Fake::answering(two_providers(82.0));
    let mut h = harness(&engine, "lucid-dark", 0.25);
    click_segment(&mut h);
    let before = engine.reads();
    engine.set(Some(two_providers(99.5)));
    // The card is taller than the smallest window: Refresh is at the end of its scroll.
    h.get_by_role_and_label(Role::Button, "Refresh")
        .scroll_to_me();
    h.run_steps(8);
    h.get_by_role_and_label(Role::Button, "Refresh").click();
    h.run_steps(4);
    assert_eq!(engine.reads(), before + 1);
    assert!(
        h.query_by_label("Claude 99.5% \u{b7} Codex 40%").is_some(),
        "the new figure"
    );
    assert!(popover_open(&h), "a press inside keeps it open");
}

#[test]
fn a_failed_read_keeps_the_last_figures_and_an_empty_one_takes_them_away() {
    let engine = Fake::answering(two_providers(82.0));
    let mut h = harness(&engine, "lucid-dark", 1.0);
    let before = engine.reads();
    engine.set(None);
    h.run_steps(20);
    assert!(engine.reads() > before, "it read again");
    assert!(h.query_by_label(TEXT).is_some());
    engine.set(Some(json!({ "providers": [], "level": "unknown" })));
    h.run_steps(20);
    assert!(!segment_there(&h), "the engine no longer holds a reading");
}

#[test]
fn it_reads_every_15s_every_60s_while_hidden_and_at_once_when_back() {
    let engine = Fake::answering(two_providers(82.0));
    let mut h = harness(&engine, "lucid-dark", 1.0);
    let start = engine.reads();
    // One-second frames, and a reply lands on the frame after its read: a read every 16 frames.
    h.run_steps(32);
    assert_eq!(engine.reads(), start + 2);
    let hide = |h: &mut Harness<'_, Shell>, on: bool| {
        h.input_mut()
            .viewports
            .entry(ViewportId::ROOT)
            .or_default()
            .minimized = Some(on);
    };
    hide(&mut h, true);
    // The read armed before hiding still goes out; after it the next is 60 s away.
    h.run_steps(17);
    let hidden = engine.reads();
    h.run_steps(35);
    assert_eq!(engine.reads(), hidden, "not every 15 s while hidden");
    hide(&mut h, false);
    h.run_steps(1);
    assert_eq!(engine.reads(), hidden + 1, "at once when back");
}

/// The color the segment's text was painted in.
fn ink(h: &Harness<'_, Shell>) -> Color32 {
    fn find(s: &Shape) -> Option<Color32> {
        match s {
            Shape::Vec(v) => v.iter().find_map(find),
            Shape::Text(t) if t.galley.text() == TEXT => {
                t.galley.job.sections.first().map(|s| s.format.color)
            }
            _ => None,
        }
    }
    h.output()
        .shapes
        .iter()
        .find_map(|c| find(&c.shape))
        .expect("the segment's text")
}

#[test]
fn the_text_is_amber_when_near_red_at_the_limit_and_dimmed_when_all_is_stale() {
    let palette = theme::palette("lucid-dark").expect("theme");
    let token = |t| palette.color(t).expect("token");
    let engine = Fake::answering(two_providers(82.0));
    let h = harness(&engine, "lucid-dark", 0.25);
    assert_eq!(ink(&h), token("amber-txt"));

    let mut full = two_providers(82.0);
    full["level"] = json!("limit");
    full["providers"][0]["stale"] = json!(true);
    let engine = Fake::answering(full.clone());
    let h = harness(&engine, "lucid-dark", 0.25);
    assert_eq!(ink(&h), token("red-txt"), "one current reading: not dimmed");

    full["providers"][1]["stale"] = json!(true);
    let engine = Fake::answering(full);
    let h = harness(&engine, "lucid-dark", 0.25);
    assert_eq!(ink(&h), token("red-txt").gamma_multiply(0.7));
}

#[test]
fn the_popover_opens_under_the_pointer_and_esc_closes_it_at_every_size() {
    let sizes = [
        NARROW,
        Vec2::new(1320.0, 860.0),
        Vec2::new(1920.0, 1080.0),
        Vec2::new(2560.0, 1440.0),
    ];
    for theme_id in ["lucid-dark", "lucid-light"] {
        for size in sizes {
            let engine = Fake::answering(two_providers(82.0));
            let mut h = harness(&engine, theme_id, 0.25);
            h.set_size(size);
            h.run_steps(4);
            let at = h.get_by_role_and_label(Role::Button, NAME).rect().center();
            h.event(egui::Event::PointerMoved(at));
            for pressed in [true, false] {
                h.event(egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            h.run_steps(4);
            assert!(popover_open(&h), "{theme_id} {size:?}");
            let report = audit_harness(&h);
            // The popover covers what is under it; its own button lying over the composer's is that.
            let own = |m: &str| m.ends_with("overlaps button \"Refresh\"");
            assert!(
                report.violations.iter().all(|v| own(&v.message)),
                "{theme_id} {size:?}: {report:?}"
            );
            h.key_press(Key::Escape);
            h.run_steps(3);
            assert!(!popover_open(&h), "{theme_id} {size:?}");
        }
    }
}

#[test]
fn the_keyboard_goes_into_the_popover_and_comes_back_on_esc() {
    let engine = Fake::answering(two_providers(82.0));
    let mut h = harness(&engine, "lucid-dark", 0.25);
    click_segment(&mut h);
    assert!(
        h.get_by_label("Refresh").accesskit_node().is_focused(),
        "into the card"
    );
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(!popover_open(&h));
    assert!(
        h.get_by_role_and_label(Role::Button, NAME)
            .accesskit_node()
            .is_focused(),
        "back to the segment"
    );
}
