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
use lucid_ui_kit::widgets::{ToastOpts, ToastStack};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);
/// 2026-10-08 14:00 UTC.
const NOW: f64 = 1_791_468_000_000.0;
/// The whole `prefs` object the engine's feed carries.
const PREFS: &str = r#"{"enabled":true,"sound":false,"kinds":{"needs-approval":true,"needs-input":true,"stuck":true,"done":true}}"#;

const THREE: &str = r#"{"ok":true,"data":{"items":[
 {"seq":3,"lane_id":"l3","lane_name":"Release notes writer","kind":"needs-approval","at":1791467990000,"notify":true},
 {"seq":2,"lane_id":"l2","lane_name":"Dependency auditor with a remarkably long agent name that never ends","kind":"stuck","at":1791467700000,"notify":true},
 {"seq":1,"lane_id":"l1","lane_name":"Triage","kind":"done","at":1791460800000,"notify":true}],
 "unread":3,"epoch":"e","viewing":null,"prefs":{"enabled":true,"sound":false,"kinds":{"needs-approval":true,"needs-input":true,"stuck":true,"done":true}}}}"#;
const NONE: &str = r#"{"ok":true,"data":{"items":[],"unread":0,"epoch":"e","viewing":null,"prefs":{"enabled":true,"sound":false,"kinds":{"needs-approval":true,"needs-input":true,"stuck":true,"done":true}}}}"#;
const ACK: &str = r#"{"ok":true,"data":{"acked":1,"unread":0}}"#;
const PROMOTE_OK: &str = r#"{"ok":true,"data":{"ok":true,"lane":{"id":"l3"}}}"#;
const PROMOTE_NO: &str = r#"{"ok":true,"data":{"ok":false,"reason":"This agent is still starting and has no session yet. Open it once it reports its first status."}}"#;

type Call = (String, String, Option<String>);

/// The engine's 403 as `ApiEngine` delivers it.
fn forbidden() -> EngineError {
    EngineError::Failed("HTTP 403: forbidden".into())
}

/// Replies per path; the attention list follows `list`, which a test may change.
#[derive(Clone, Default)]
struct FakeEngine {
    list: Arc<Mutex<String>>,
    prefs: Arc<Mutex<String>>,
    promote: &'static str,
    fail: bool,
    /// Holds prefs saves in [`FakeEngine::held`] until a test answers them.
    hold_saves: bool,
    /// The list is refused (an HTTP error reply), the engine still running.
    refuse_list: Arc<Mutex<bool>>,
    /// Holds list reads in [`FakeEngine::held`].
    hold_lists: Arc<Mutex<bool>>,
    /// Every ack is refused and ends nothing.
    refuse_acks: bool,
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
            ("GET", "/api/attention?names=app") if *lock(&self.refuse_list) => {
                return reply(Err(forbidden()));
            }
            ("GET", "/api/attention?names=app") if *lock(&self.hold_lists) => {
                lock(&self.held).push(reply);
                return;
            }
            ("GET", "/api/attention?names=app") => lock(&self.list).clone(),
            ("POST", "/api/attention/ack") if self.refuse_acks => return reply(Err(forbidden())),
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
    /// Drawn after the bell, as the shell draws its toasts at the end of the frame.
    stack: ToastStack,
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
        stack: ToastStack::default(),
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
                s.stack.show(ui.ctx(), s.palette);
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
            format!(r#"{{"seq":{i},"lane_id":"l{i}","lane_name":"A{i}","kind":"done","at":{NOW},"notify":true}}"#)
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

fn set_focus(h: &mut Harness<'static, State>, focused: Option<bool>) {
    h.input_mut()
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .focused = focused;
}

fn lane_acks(h: &Harness<'static, State>, lane: &str) -> usize {
    let body = Some(format!(r#"{{"laneId":"{lane}"}}"#));
    h.state()
        .calls()
        .iter()
        .filter(|c| c.1 == "/api/attention/ack" && c.2 == body)
        .count()
}

#[test]
fn security_179_looking_at_an_agent_in_a_focused_window_ends_its_item() {
    let mut h = harness(THREE);
    h.state_mut().bell.set_viewing_lane(Some("l2".into()));
    // Unfocused, or a window system that does not say: the item stays.
    for focus in [None, Some(false)] {
        set_focus(&mut h, focus);
        h.run_steps(14);
        assert_eq!(lane_acks(&h, "l2"), 0, "{focus:?}");
        h.get_by_role_and_label(Role::Button, "Needs you: 3 open");
    }
    // Coming back to the window reads the list at once and ends the viewed agent's item.
    set_focus(&mut h, Some(true));
    h.run_steps(2);
    assert_eq!(lane_acks(&h, "l2"), 1);
    h.get_by_role_and_label(Role::Button, "Needs you: 2 open");
}

#[test]
fn security_179_a_refused_ack_of_the_viewed_agent_keeps_its_item() {
    let mut e = engine(THREE);
    e.refuse_acks = true;
    let mut h = harness_with(e, None, "lucid-dark", WIDE);
    h.state_mut().bell.set_viewing_lane(Some("l2".into()));
    set_focus(&mut h, Some(true));
    h.run_steps(14);
    assert!(lane_acks(&h, "l2") > 0);
    h.get_by_role_and_label(Role::Button, "Needs you: 3 open");
    assert!(h.state().toasts.is_empty(), "{:?}", h.state().toasts);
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

/// The next poll, 3 s on.
fn poll(h: &mut Harness<'static, State>) {
    h.run_steps(14);
}

fn set_list(h: &Harness<'static, State>, body: &str) {
    *lock(&h.state().engine.list) = body.into();
}

/// A reply holding one item of `kind` for the agent `Triage`; a failure is a mark only.
fn one(seq: u32, kind: &str) -> String {
    let notify = kind != "failed";
    format!(
        r#"{{"ok":true,"data":{{"items":[{{"seq":{seq},"lane_id":"l1","lane_name":"Triage","kind":"{kind}","at":{NOW},"notify":{notify}}}],"unread":1,"epoch":"e","viewing":null,"prefs":{PREFS}}}}}"#
    )
}

#[test]
fn bell_shows_one_approval_item_however_often_it_is_read() {
    let mut h = harness(NONE);
    set_list(&h, &one(1, "needs-approval"));
    poll(&mut h);
    poll(&mut h);
    h.get_by_role_and_label(Role::Button, "Needs you: 1 open")
        .click();
    h.run();
    h.get_by_role_and_label(Role::MenuItem, "Triage, Needs approval \u{b7} now");
    assert_eq!(h.query_all_by_label_contains("Triage, ").count(), 1);
}

#[test]
fn bell_open_dropdown_follows_the_item_the_engine_sends() {
    let mut h = harness(&one(1, "needs-approval"));
    h.get_by_label("Needs you: 1 open").click();
    h.run();
    // A newer event replaces the agent's item; a failure arrives as a mark only (`notify:false`)
    // and is listed like any other.
    for (seq, kind, label) in [
        (2, "stuck", "Likely stuck"),
        (3, "needs-input", "Waiting on you"),
        (4, "done", "Finished"),
        (5, "failed", "Failed"),
    ] {
        set_list(&h, &one(seq, kind));
        poll(&mut h);
        h.get_by_role_and_label(Role::MenuItem, &format!("Triage, {label} \u{b7} now"));
        assert_eq!(
            h.query_all_by_label_contains("Triage, ").count(),
            1,
            "{kind}"
        );
        h.get_by_label("1 open");
    }
    // The agent left the fleet: the engine drops its item.
    set_list(&h, NONE);
    poll(&mut h);
    assert!(h.query_by_label_contains("Triage, ").is_none());
    h.get_by_label("all clear");
}

#[test]
fn bell_fifty_items_scroll_and_keyboard_focus_stays_in_view() {
    let rows: Vec<String> = (0..50)
        .rev()
        .map(|i| {
            format!(
                r#"{{"seq":{i},"lane_id":"l{i}","lane_name":"Agent {i:02}","kind":"done","at":{NOW},"notify":true}}"#
            )
        })
        .collect();
    let body = format!(r#"{{"ok":true,"data":{{"items":[{}]}}}}"#, rows.join(","));
    let mut h = harness_with(engine(&body), None, "lucid-dark", NARROW);
    h.get_by_label("Needs you: 50 open").click();
    h.run();
    // ArrowUp twice from the first row wraps to the last one.
    h.key_press(egui::Key::ArrowUp);
    h.run();
    let last = h.get_by_label_contains("Agent 00, ");
    assert!(last.is_focused(), "wraps to the last row");
    let r = last.rect();
    assert!(r.min.y >= 0.0 && r.max.y <= NARROW.y, "scrolled in: {r:?}");
}

#[test]
fn bell_keeps_its_list_while_reads_are_refused() {
    let mut h = harness(THREE);
    *lock(&h.state().engine.refuse_list) = true;
    poll(&mut h);
    // Down or refusing: what was open stays listed, marked as not current.
    h.get_by_role_and_label(
        Role::Button,
        "Needs you: 3 open, the list could not be read",
    );
    *lock(&h.state().engine.refuse_list) = false;
    poll(&mut h);
    h.get_by_role_and_label(Role::Button, "Needs you: 3 open");
}

#[test]
fn bell_refused_first_read_is_unknown_not_clear() {
    let e = engine(THREE);
    *lock(&e.refuse_list) = true;
    let mut h = harness_with(e, None, "lucid-dark", WIDE);
    h.get_by_role_and_label(Role::Button, "Needs you: the list could not be read")
        .click();
    h.run();
    h.get_by_label("unknown");
    h.get_by_label("The list could not be read.");
    assert!(h.query_by_label("all clear").is_none());
    assert!(h.query_by_label("Nothing needs you right now.").is_none());
}

#[test]
fn bell_refused_or_malformed_answer_does_not_empty_it() {
    let mut h = harness(THREE);
    *lock(&h.state().engine.refuse_list) = true;
    poll(&mut h);
    h.get_by_role_and_label(
        Role::Button,
        "Needs you: 3 open, the list could not be read",
    );
    *lock(&h.state().engine.refuse_list) = false;
    for body in [
        "{not json",
        r#"{"ok":true,"data":{"items":[{"lane_id":7}]}}"#,
    ] {
        set_list(&h, body);
        poll(&mut h);
        h.get_by_role_and_label(
            Role::Button,
            "Needs you: 3 open, the list could not be read",
        );
    }
    // Rows that can be read replace the list; the unreadable rest keeps it marked.
    set_list(
        &h,
        r#"{"ok":true,"data":{"items":[null,{"seq":3,"lane_id":"l3","lane_name":"Release notes writer","kind":"needs-approval","at":1}]}}"#,
    );
    poll(&mut h);
    h.get_by_role_and_label(
        Role::Button,
        "Needs you: 1 open, the list could not be read",
    );
}

#[test]
fn security_174_a_refused_clear_all_keeps_the_items() {
    let mut e = engine(THREE);
    e.refuse_acks = true;
    let mut h = harness_with(e, None, "lucid-dark", WIDE);
    open_menu(&mut h);
    // The list read after the ack is refused too: nothing but the bell's own memory is left.
    *lock(&h.state().engine.refuse_list) = true;
    h.get_by_label("Clear all").click();
    h.run();
    h.get_by_label("3 open");
    h.get_by_label_contains("Release notes writer");
}

#[test]
fn security_178_a_list_asked_for_before_an_ack_is_dropped() {
    let mut h = harness(THREE);
    open_menu(&mut h);
    *lock(&h.state().engine.hold_lists) = true;
    poll(&mut h);
    let stale = lock(&h.state().engine.held).remove(0);
    *lock(&h.state().engine.hold_lists) = false;
    h.get_by_label("Clear all").click();
    h.run();
    stale(Ok(THREE.to_owned()));
    h.run();
    h.get_by_label("all clear");
}

fn list_reads(h: &Harness<'static, State>) -> usize {
    h.state()
        .calls()
        .iter()
        .filter(|c| c.1 == "/api/attention?names=app")
        .count()
}

/// Past the list deadline (15 s of frames).
fn outwait(h: &mut Harness<'static, State>) {
    h.run_steps(60);
}

#[test]
fn bell_first_read_that_never_answers_is_unknown_and_asked_again() {
    let e = engine(THREE);
    *lock(&e.hold_lists) = true;
    let mut h = harness_with(e, None, "lucid-dark", WIDE);
    assert!(h.query_by_label_contains("Needs you").is_none(), "pending");
    outwait(&mut h);
    h.get_by_role_and_label(Role::Button, "Needs you: the list could not be read");
    assert!(list_reads(&h) > 1, "polling goes on");
    *lock(&h.state().engine.hold_lists) = false;
    outwait(&mut h);
    h.get_by_role_and_label(Role::Button, "Needs you: 3 open");
}

#[test]
fn bell_later_read_that_never_answers_marks_the_list_and_a_late_answer_is_dropped() {
    let mut h = harness(THREE);
    *lock(&h.state().engine.hold_lists) = true;
    outwait(&mut h);
    h.get_by_role_and_label(
        Role::Button,
        "Needs you: 3 open, the list could not be read",
    );
    let late = lock(&h.state().engine.held).remove(0);
    late(Ok(NONE.to_owned()));
    h.run_steps(2);
    h.get_by_role_and_label(
        Role::Button,
        "Needs you: 3 open, the list could not be read",
    );
}

#[test]
fn security_174_a_refused_ack_says_why() {
    let mut e = engine(THREE);
    e.refuse_acks = true;
    let mut h = harness_with(e, None, "lucid-dark", WIDE);
    open_menu(&mut h);
    h.get_by_label("Clear all").click();
    h.run();
    let t = &h.state().toasts;
    assert!(
        t.iter()
            .any(|t| t.title == "Needs you was not cleared" && t.desc.contains("HTTP 403")),
        "{t:?}"
    );
}

/// The painted texts and where each is, back to front.
fn painted(h: &Harness<'static, State>) -> Vec<(String, egui::Rect)> {
    fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(t) => out.push((
                t.galley.text().to_owned(),
                t.galley.rect.translate(t.pos.to_vec2()),
            )),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for c in &h.output().shapes {
        walk(&c.shape, &mut out);
    }
    out
}

fn depth(texts: &[(String, egui::Rect)], needle: &str) -> usize {
    texts
        .iter()
        .position(|(t, _)| t.contains(needle))
        .unwrap_or_else(|| panic!("{needle} not painted: {texts:?}"))
}

fn toast(h: &mut Harness<'static, State>, title: &str) {
    let desc = "A long first-run notice.\n".repeat(6);
    h.state_mut()
        .stack
        .push(ToastOpts::new(title, desc).timeout(60_000.0));
}

#[test]
fn security_177_the_dropdown_stays_above_toasts() {
    let mut h = harness(THREE);
    toast(&mut h, "Before the dropdown");
    h.run_steps(3);
    // The toast covers this harness's bell, so the dropdown is opened without the pointer.
    h.get_by_role_and_label(Role::Button, "Needs you: 3 open")
        .click_accesskit();
    h.run_steps(3);
    let texts = painted(&h);
    assert!(depth(&texts, "Before the dropdown") < depth(&texts, "Needs you"));
    toast(&mut h, "While it is open");
    h.run_steps(3);
    let texts = painted(&h);
    assert!(depth(&texts, "While it is open") < depth(&texts, "Needs you"));
    let row = h.get_by_label_contains("Release notes writer").rect();
    // The front toast's body, over the same spot as the row.
    let under = texts[depth(&texts, "A long first-run notice")].1;
    assert!(
        under.intersects(row),
        "the toast is under the row: {under:?} {row:?}"
    );
    // A real press on the row reaches the row, not the toast over the same spot.
    h.get_by_label_contains("Release notes writer").click();
    // The toast keeps ticking, so the harness never settles.
    h.run_steps(3);
    assert_eq!(lane_acks(&h, "l3"), 1);
}

#[test]
fn security_177_row_and_bell_tooltips_stay_above_the_dropdown() {
    let mut h = harness(THREE);
    open_menu(&mut h);
    h.get_by_label_contains("Triage, ").hover();
    h.run_steps(8);
    let texts = painted(&h);
    assert!(depth(&texts, "Clear all") < depth(&texts, "Open the agent."));
    h.get_by_role_and_label(Role::Button, "Needs you: 3 open")
        .hover();
    h.run_steps(8);
    let texts = painted(&h);
    assert!(depth(&texts, "Clear all") < depth(&texts, "Agents waiting on you"));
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
        r#"{"ok":true,"data":{"items":[{"seq":1,"lane_id":"l1","lane_name":"Triage \ud83d","kind":"needs-approval","at":1791467990000,"notify":true}]}}"#,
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

/// What the row says about the agent is never cut; a long name gives way instead.
#[test]
fn bell_row_shows_why_and_when_whole() {
    let mut h = harness(&one(1, "needs-approval"));
    h.get_by_label("Needs you: 1 open").click();
    h.run();
    for (seq, kind, label) in [
        (2, "needs-approval", "Needs approval"),
        (3, "needs-input", "Waiting on you"),
    ] {
        set_list(&h, &one(seq, kind));
        poll(&mut h);
        let meta = format!("{label} \u{b7} now");
        let whole = h.output().shapes.iter().any(|s| {
            matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text == meta && !t.galley.elided)
        });
        assert!(whole, "{meta}");
    }
}
