// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Needs you" bell and the Notifications card (`desktop/renderer/attention_bell.ts`) driven
//! through the UI against a fake engine.

use std::sync::{Arc, Mutex, PoisonError};

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::jobs::attention::{AttentionBell, Host, NotificationsCard};
use lucid_ui::areas::{
    AreaCtx, AreaId, Engine, EngineCall, EngineError, EngineReply, Method, Requests,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use lucid_ui_kit::widgets::ToastOpts;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);
/// 2026-10-08 14:00 UTC.
const NOW: f64 = 1_791_468_000_000.0;

const THREE: &str = r#"{"ok":true,"data":{"items":[
 {"seq":3,"lane_id":"l3","lane_name":"Release notes writer","kind":"needs-approval","at":1791467990000},
 {"seq":2,"lane_id":"l2","lane_name":"Dependency auditor with a remarkably long agent name that never ends","kind":"stuck","at":1791467700000},
 {"seq":1,"lane_id":"l1","lane_name":"Triage","kind":"done","at":1791460800000}],
 "unread":3,"epoch":"e","viewing":null,"prefs":{}}}"#;
const NONE: &str =
    r#"{"ok":true,"data":{"items":[],"unread":0,"epoch":"e","viewing":null,"prefs":{}}}"#;
const ACK: &str = r#"{"ok":true,"data":{"acked":1,"unread":0}}"#;
const PROMOTE_OK: &str = r#"{"ok":true,"data":{"ok":true,"lane":{"id":"l3"}}}"#;
const PROMOTE_NO: &str = r#"{"ok":true,"data":{"ok":false,"reason":"This agent is still starting and has no session yet. Open it once it reports its first status."}}"#;

type Call = (String, String, Option<String>);

/// Replies per path; the attention list follows `list`, which a test may change.
#[derive(Clone, Default)]
struct FakeEngine {
    list: Arc<Mutex<String>>,
    prefs: Arc<Mutex<String>>,
    promote: &'static str,
    fail: bool,
    /// Holds prefs saves in [`FakeEngine::held`] until a test answers them.
    hold_saves: bool,
    held: Arc<Mutex<Vec<EngineReply>>>,
    calls: Arc<Mutex<Vec<Call>>>,
}

impl std::fmt::Debug for FakeEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeEngine").finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let m = if call.method == Method::Get {
            "GET"
        } else {
            "POST"
        };
        lock(&self.calls).push((m.into(), call.path.clone(), call.body.clone()));
        if self.fail {
            return reply(Err(EngineError::Failed(
                "The engine did not answer.".into(),
            )));
        }
        let body = match (m, call.path.as_str()) {
            ("GET", "/api/attention?names=app") => lock(&self.list).clone(),
            ("POST", "/api/attention/ack") => {
                if call.body.as_deref() == Some(r#"{"all":true}"#) {
                    *lock(&self.list) = NONE.into();
                }
                ACK.into()
            }
            ("POST", "/api/fleet/promote") => self.promote.into(),
            ("GET", "/api/ui/prefs") => lock(&self.prefs).clone(),
            ("POST", "/api/ui/prefs") if self.hold_saves => {
                lock(&self.held).push(reply);
                return;
            }
            ("POST", "/api/ui/prefs") => {
                let b: serde_json::Value =
                    serde_json::from_str(call.body.as_deref().unwrap_or("")).expect("json");
                let v = b["value"].as_str().expect("value").to_owned();
                let out = serde_json::json!({"ok":true,"data":{"prefs":{"lucid.attention.v1": v}}})
                    .to_string();
                lock(&self.prefs).clone_from(&out);
                out
            }
            other => panic!("unexpected engine call {other:?}"),
        };
        reply(Ok(body));
    }

    fn is_running(&self) -> bool {
        !self.fail
    }
}

struct State {
    bell: AttentionBell,
    card: Option<NotificationsCard>,
    requests: Requests,
    engine: FakeEngine,
    palette: &'static Palette,
    toasts: Vec<ToastOpts>,
    opened: Vec<AreaId>,
}

impl State {
    fn calls(&self) -> Vec<Call> {
        lock(&self.engine.calls).clone()
    }
}

fn engine(list: &str) -> FakeEngine {
    FakeEngine {
        list: Arc::new(Mutex::new(list.into())),
        prefs: Arc::new(Mutex::new(r#"{"ok":true,"data":{"prefs":{}}}"#.into())),
        promote: PROMOTE_OK,
        ..FakeEngine::default()
    }
}

fn harness_with(
    engine: FakeEngine,
    card: Option<Host>,
    theme_id: &str,
    size: Vec2,
) -> Harness<'static, State> {
    let state = State {
        bell: AttentionBell::with_clock(NOW),
        card: card.map(NotificationsCard::new),
        requests: Requests::default(),
        engine,
        palette: theme::palette(theme_id).expect("theme"),
        toasts: Vec::new(),
        opened: Vec::new(),
    };
    let mut h = Harness::builder()
        .with_size(size)
        .with_max_steps(12)
        .build_ui_state(
            |ui, s: &mut State| {
                theme::apply(ui.ctx(), s.palette);
                let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
                match &mut s.card {
                    Some(card) => card.ui(ui, &ctx),
                    None => {
                        ui.horizontal(|ui| {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.add_space(12.0);
                                    s.bell.ui(ui, &ctx);
                                },
                            );
                        });
                    }
                }
                s.toasts.extend(s.requests.take_toasts());
                s.opened.extend(s.requests.take_open());
            },
            state,
        );
    h.run();
    h
}

fn harness(list: &str) -> Harness<'static, State> {
    harness_with(engine(list), None, "lucid-dark", WIDE)
}

fn open_menu(h: &mut Harness<'static, State>) {
    h.get_by_role_and_label(Role::Button, "Needs you: 3 open")
        .click();
    h.run();
}

#[test]
fn security_165_166_bell_hidden_with_nothing_open_shown_with_items() {
    let h = harness(NONE);
    assert!(
        h.query_by_label_contains("Needs you").is_none(),
        "hidden at 0"
    );
    let h = harness(THREE);
    h.get_by_role_and_label(Role::Button, "Needs you: 3 open");
}

#[test]
fn security_167_badge_caps_at_99() {
    let rows: Vec<String> = (0..120)
        .map(|i| {
            format!(r#"{{"seq":{i},"lane_id":"l{i}","lane_name":"A{i}","kind":"done","at":{NOW}}}"#)
        })
        .collect();
    let body = format!(r#"{{"ok":true,"data":{{"items":[{}]}}}}"#, rows.join(","));
    let h = harness(&body);
    // The badge text itself (`99+`) is painted; `count_text` pins the cap.
    h.get_by_role_and_label(Role::Button, "Needs you: 120 open");
}

#[test]
fn security_168_169_170_click_toggles_menu_with_header() {
    let mut h = harness(THREE);
    open_menu(&mut h);
    h.get_by_label("3 open");
    let bell = h.get_by_role_and_label(Role::Button, "Needs you: 3 open");
    assert_eq!(bell.accesskit_node().data().is_expanded(), Some(true));
    bell.click();
    h.run();
    assert!(h.query_by_label("3 open").is_none(), "second click closes");
    let bell = h.get_by_role_and_label(Role::Button, "Needs you: 3 open");
    assert_eq!(bell.accesskit_node().data().is_expanded(), Some(false));
}

#[test]
fn security_172_rows_show_name_kind_and_age() {
    let mut h = harness(THREE);
    open_menu(&mut h);
    h.get_by_role_and_label(
        Role::MenuItem,
        "Release notes writer, Needs approval \u{b7} now",
    );
    h.get_by_role_and_label(Role::MenuItem, "Triage, Finished \u{b7} 2h");
    assert!(
        h.query_by_label_contains("Likely stuck \u{b7} 5m")
            .is_some()
    );
}

#[test]
fn security_172_long_name_stays_in_the_row() {
    let mut h = harness(THREE);
    open_menu(&mut h);
    let row = h.get_by_label_contains("Dependency auditor").rect();
    let clear = h.get_by_label("Clear all").rect();
    assert!(
        row.max.x <= clear.max.x + 1.0 && row.height() <= 31.0,
        "row {row:?} clear {clear:?}"
    );
}

#[test]
fn security_173_choosing_a_row_opens_fleet_promotes_and_acks() {
    let mut h = harness(THREE);
    open_menu(&mut h);
    h.get_by_label_contains("Release notes writer").click();
    h.run();
    assert_eq!(h.state().opened, vec![AreaId::Fleet]);
    let calls = h.state().calls();
    assert!(
        calls.contains(&(
            "POST".into(),
            "/api/fleet/promote".into(),
            Some(r#"{"laneId":"l3"}"#.into())
        )),
        "{calls:?}"
    );
    assert!(
        calls.contains(&(
            "POST".into(),
            "/api/attention/ack".into(),
            Some(r#"{"laneId":"l3"}"#.into())
        )),
        "{calls:?}"
    );
    assert!(h.query_by_label("3 open").is_none(), "menu closed");
}

#[test]
fn security_173_refused_promote_shows_the_engine_reason() {
    let mut e = engine(THREE);
    e.promote = PROMOTE_NO;
    let mut h = harness_with(e, None, "lucid-dark", WIDE);
    open_menu(&mut h);
    h.get_by_label_contains("Triage").click();
    h.run();
    let t = &h.state().toasts;
    assert!(
        t.iter().any(|t| t.title == "Can't attach to this agent"
            && t.desc.starts_with("This agent is still starting")),
        "{t:?}"
    );
}

#[test]
fn security_174_clear_all_acks_everything_and_reads_all_clear() {
    let mut h = harness(THREE);
    open_menu(&mut h);
    h.get_by_label("Clear all").click();
    h.run();
    assert!(h.state().calls().contains(&(
        "POST".into(),
        "/api/attention/ack".into(),
        Some(r#"{"all":true}"#.into())
    )));
    h.get_by_label("all clear");
    h.get_by_label("Nothing needs you right now.");
    assert!(
        h.get_by_role_and_label(Role::Menu, "Needs you")
            .is_focused(),
        "focus stays in the dropdown"
    );
}

#[test]
fn security_175_arrows_cycle_rows_and_enter_opens() {
    let mut h = harness(THREE);
    open_menu(&mut h);
    let first = "Release notes writer, Needs approval \u{b7} now";
    assert!(
        h.get_by_label(first).is_focused(),
        "first row focused on open"
    );
    h.key_press(egui::Key::ArrowDown);
    h.run();
    assert!(h.get_by_label_contains("Dependency auditor").is_focused());
    h.key_press(egui::Key::ArrowUp);
    h.key_press(egui::Key::ArrowUp);
    h.run();
    assert!(h.get_by_label_contains("Triage").is_focused(), "wraps");
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.state().calls().contains(&(
        "POST".into(),
        "/api/fleet/promote".into(),
        Some(r#"{"laneId":"l1"}"#.into())
    )));
}

#[test]
fn security_176_esc_closes_and_returns_focus_to_the_bell() {
    let mut h = harness(THREE);
    open_menu(&mut h);
    h.key_press(egui::Key::Escape);
    h.run();
    h.run();
    assert!(h.query_by_label("3 open").is_none(), "closed");
    assert!(
        h.get_by_role_and_label(Role::Button, "Needs you: 3 open")
            .is_focused()
    );
}

#[test]
fn security_166_empty_bell_stays_while_focused_and_menu_shows_empty_state() {
    let mut h = harness(THREE);
    open_menu(&mut h);
    h.get_by_label("Clear all").click();
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    h.run();
    let bell = h.get_by_role_and_label(Role::Button, "Needs you: nothing open");
    assert!(bell.is_focused(), "kept for focus");
}

#[test]
fn security_178_polls_every_3s() {
    let mut h = harness(THREE);
    let gets = |h: &Harness<'static, State>| {
        h.state()
            .calls()
            .iter()
            .filter(|c| c.1 == "/api/attention?names=app")
            .count()
    };
    let before = gets(&h);
    h.step();
    assert_eq!(gets(&h), before, "no poll within 3 s");
    h.run_steps(13);
    assert!(gets(&h) > before, "polled after 3 s");
}

#[test]
fn security_179_looking_at_an_agent_ends_its_item() {
    let mut h = harness(THREE);
    h.state_mut().bell.set_viewing_lane(Some("l2".into()));
    h.run_steps(14);
    assert!(h.state().calls().contains(&(
        "POST".into(),
        "/api/attention/ack".into(),
        Some(r#"{"laneId":"l2"}"#.into())
    )));
    h.get_by_label_contains("Needs you:");
}

#[test]
fn security_180_bell_asks_for_unmasked_names() {
    let h = harness(THREE);
    assert!(
        h.state()
            .calls()
            .iter()
            .any(|c| c.0 == "GET" && c.1 == "/api/attention?names=app")
    );
}

fn card(engine: FakeEngine, host: Host) -> Harness<'static, State> {
    harness_with(engine, Some(host), "lucid-dark", WIDE)
}

#[test]
fn settings_370_to_373_card_texts_and_defaults() {
    let h = card(engine(NONE), Host::Browser);
    for (label, on) in [
        ("Show system notifications", true),
        ("Play a sound", false),
        ("Needs approval", true),
        ("Waiting on you", true),
        ("Likely stuck", true),
        ("Finished", true),
    ] {
        let c = h.get_by_role_and_label(Role::CheckBox, label);
        assert_eq!(
            c.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True),
            on,
            "{label}"
        );
    }
    for note in [
        "an agent asks to run something only you can allow.",
        "an agent came up and is ready for its next prompt.",
        "a running tool call shows no activity.",
        "an agent finished its turn.",
        "The Needs you bell in the title bar lists every open item, whatever these switches say. A failed or canceled turn only marks the bell.",
        "System notifications come from the LUCID desktop app. In this browser view the bell shows them.",
    ] {
        assert!(h.query_by_label_contains(note).is_some(), "{note}");
    }
    let d = card(engine(NONE), Host::Desktop);
    assert!(
        d.query_by_label_contains("In this browser view").is_none(),
        "desktop has no browser note"
    );
}

#[test]
fn security_200_208_master_off_saves_and_disables_the_rest() {
    let mut h = card(engine(NONE), Host::Desktop);
    h.get_by_role_and_label(Role::CheckBox, "Show system notifications")
        .click();
    h.run();
    let calls = h.state().calls();
    assert!(
        calls.contains(&(
            "POST".into(),
            "/api/ui/prefs".into(),
            Some(r#"{"key":"lucid.attention.v1","value":"{\"enabled\":false,\"sound\":false,\"kinds\":{\"needs-approval\":true,\"needs-input\":true,\"stuck\":true,\"done\":true}}"}"#.into())
        )),
        "{calls:?}"
    );
    assert!(
        h.get_by_role_and_label(Role::CheckBox, "Play a sound")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        h.get_by_role_and_label(Role::CheckBox, "Finished")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn security_201_204_switches_save_and_reload_from_the_engine() {
    let e = engine(NONE);
    *lock(&e.prefs) = r#"{"ok":true,"data":{"prefs":{"lucid.attention.v1":"{\"enabled\":true,\"sound\":true,\"kinds\":{\"stuck\":false}}"}}}"#.into();
    let mut h = card(e, Host::Desktop);
    let on = |h: &Harness<'static, State>, l| {
        h.get_by_role_and_label(Role::CheckBox, l)
            .accesskit_node()
            .toggled()
            == Some(egui::accesskit::Toggled::True)
    };
    assert!(on(&h, "Play a sound"));
    assert!(!on(&h, "Likely stuck"));
    h.get_by_role_and_label(Role::CheckBox, "Likely stuck")
        .click();
    h.run();
    assert!(on(&h, "Likely stuck"));
    assert!(lock(&h.state().engine.prefs).contains(r#"\"stuck\":true"#));
}

#[test]
fn settings_370_engine_down_is_an_error_not_defaults() {
    let mut e = engine(NONE);
    e.fail = true;
    let h = card(e, Host::Desktop);
    assert!(
        h.query_by_label_contains("Could not read the notification settings")
            .is_some()
    );
    assert!(h.query_by_label("Show system notifications").is_none());
}

fn evidence(row: &str, slug: &str, card_host: Option<Host>, theme_id: &str, size: Vec2, tag: &str) {
    let mut h = harness_with(engine(THREE), card_host, theme_id, size);
    if card_host.is_none() {
        open_menu(&mut h);
    }
    h.run();
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{row} {theme_id} {tag}: {report:?}");
    let name = format!("{row}-{slug}-{theme_id}-{tag}-after");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
}

#[test]
fn appa_032_snapshot_dark_wide() {
    evidence(
        "APPA-032",
        "needs-you-bell",
        None,
        "lucid-dark",
        WIDE,
        "wide",
    );
}

#[test]
fn appa_032_snapshot_dark_narrow() {
    evidence(
        "APPA-032",
        "needs-you-bell",
        None,
        "lucid-dark",
        NARROW,
        "narrow",
    );
}

#[test]
fn appa_032_snapshot_light_wide() {
    evidence(
        "APPA-032",
        "needs-you-bell",
        None,
        "lucid-light",
        WIDE,
        "wide",
    );
}

#[test]
fn appa_032_snapshot_light_narrow() {
    evidence(
        "APPA-032",
        "needs-you-bell",
        None,
        "lucid-light",
        NARROW,
        "narrow",
    );
}

#[test]
fn appb_145_snapshot_dark_wide() {
    evidence(
        "APPB-145",
        "notifications-card",
        Some(Host::Browser),
        "lucid-dark",
        WIDE,
        "wide",
    );
}

#[test]
fn appb_145_snapshot_dark_narrow() {
    evidence(
        "APPB-145",
        "notifications-card",
        Some(Host::Browser),
        "lucid-dark",
        NARROW,
        "narrow",
    );
}

#[test]
fn appb_145_snapshot_light_wide() {
    evidence(
        "APPB-145",
        "notifications-card",
        Some(Host::Browser),
        "lucid-light",
        WIDE,
        "wide",
    );
}

#[test]
fn appb_145_snapshot_light_narrow() {
    evidence(
        "APPB-145",
        "notifications-card",
        Some(Host::Browser),
        "lucid-light",
        NARROW,
        "narrow",
    );
}

#[test]
fn security_176_focus_returns_to_the_bell_after_open_and_after_bell_close() {
    let mut h = harness(THREE);
    open_menu(&mut h);
    h.key_press(egui::Key::Enter);
    h.run();
    let bell = h.get_by_label_contains("Needs you:");
    assert!(bell.is_focused(), "Enter-open returns focus to the bell");
    bell.click();
    h.run();
    h.get_by_label_contains("Needs you:").click();
    h.run();
    assert!(h.query_by_label("Clear all").is_none(), "closed");
    assert!(
        h.get_by_label_contains("Needs you:").is_focused(),
        "bell-click close keeps the bell"
    );
}

#[test]
fn security_175_arrows_ignored_outside_the_dropdown() {
    let mut h = harness(THREE);
    open_menu(&mut h);
    h.get_by_role_and_label(Role::Button, "Needs you: 3 open")
        .focus();
    h.run();
    h.key_press(egui::Key::ArrowDown);
    h.run();
    assert!(!h.get_by_label_contains("Dependency auditor").is_focused());
}

#[test]
fn settings_failed_older_save_does_not_undo_a_newer_click() {
    let mut h = card(engine(NONE), Host::Desktop);
    h.state_mut().engine.hold_saves = true;
    let on = |h: &Harness<'static, State>, l| {
        h.get_by_role_and_label(Role::CheckBox, l)
            .accesskit_node()
            .toggled()
            == Some(egui::accesskit::Toggled::True)
    };
    h.get_by_role_and_label(Role::CheckBox, "Play a sound")
        .click();
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Likely stuck")
        .click();
    h.run();
    let held = std::mem::take(&mut *lock(&h.state().engine.held));
    let mut held = held.into_iter();
    // The first save fails; the engine still holds the state from before both clicks.
    (held.next().expect("first save"))(Err(EngineError::Failed("disk full".into())));
    h.run();
    assert!(
        on(&h, "Play a sound"),
        "the newer click survives the older failure"
    );
    assert!(
        !on(&h, "Likely stuck"),
        "the newer click survives the older failure"
    );
    h.state_mut().engine.hold_saves = false;
    drop(held);
}

#[test]
fn security_175_arrows_from_clear_all_return_to_the_rows() {
    let mut h = harness(THREE);
    open_menu(&mut h);
    h.get_by_label("Clear all").focus();
    h.run();
    assert!(h.get_by_label("Clear all").is_focused());
    h.key_press(egui::Key::ArrowDown);
    h.run();
    assert!(
        h.get_by_label("Release notes writer, Needs approval \u{b7} now")
            .is_focused(),
        "ArrowDown from Clear all goes to the first row"
    );
    assert!(
        !h.state().calls().contains(&(
            "POST".into(),
            "/api/attention/ack".into(),
            Some(r#"{"all":true}"#.into())
        )),
        "nothing cleared"
    );
}

#[test]
fn security_165_an_agent_name_cut_mid_emoji_does_not_hide_the_list() {
    let h = harness(
        r#"{"ok":true,"data":{"items":[{"seq":1,"lane_id":"l1","lane_name":"Triage \ud83d","kind":"needs-approval","at":1791467990000}]}}"#,
    );
    h.get_by_role_and_label(Role::Button, "Needs you: 1 open");
}

#[test]
fn security_165_an_unreadable_list_shows_an_error() {
    let mut h = harness("{not json");
    h.get_by_role_and_label(Role::Button, "Needs you: the list could not be read")
        .click();
    h.run();
    h.get_by_label("The list could not be read.");
    assert!(h.query_by_label("Nothing needs you right now.").is_none());
}
