// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the shell mounts outside the areas, driven through the whole window: About on the rail,
//! What's new after an upgrade, the update card, the "Needs you" bell and the recovery
//! supervisor. Snapshot evidence and a box audit of each.

mod lockdown_off;

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use egui::accesskit::Role;
use egui::{Key, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_api::ChatEvent;
use lucid_ui::areas::jobs::about::{UpdatePhase, UpdateState};
use lucid_ui::areas::{
    AreaId, Engine, EngineCall, EngineError, EngineReply, EngineStream, Relaunch, RelaunchOutcome,
    StreamCall, StreamSink,
};
use lucid_ui::shell::{MIN_SIZE, Nav, Shell};
use lucid_ui_kit::audit::audit_harness;
use serde_json::json;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
const EVIDENCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
/// A release of the shipped manifest, newer than `1.0.0`.
const VERSION: &str = "2.8.2-beta.4";

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An engine that answers by path, and keeps the chat stream for the test to feed.
#[derive(Default, Clone)]
struct Fake {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    /// Status probes go unanswered with an error.
    down: Arc<Mutex<bool>>,
    /// `running` in `/api/chat/status`.
    running: Arc<Mutex<bool>>,
    sinks: Arc<Mutex<Vec<StreamSink>>>,
    /// The last run was an older version: What's new is due.
    upgraded: bool,
    /// One secret request is pending.
    secret: Arc<Mutex<bool>>,
}

impl fmt::Debug for Fake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fake").finish_non_exhaustive()
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        let path = call.path.clone();
        lock(&self.calls).push(call);
        let data = match path.as_str() {
            "/api/session-health" | "/api/chat/status" if *lock(&self.down) => {
                return reply(Err(EngineError::Failed("connection refused".into())));
            }
            "/api/session-health" => json!({ "master": {} }),
            "/api/chat/status" => json!({ "running": *lock(&self.running) }),
            "/api/build-info" => json!({ "version": VERSION }),
            "/api/settings" => {
                let seen = if self.upgraded { "1.0.0" } else { VERSION };
                json!({ "whatsNewSeen": seen, "role": "developer" })
            }
            "/api/auth" => json!({}),
            "/api/local-providers" => json!({ "providers": [] }),
            "/api/secret/pending" if *lock(&self.secret) => json!({ "requests": [{
                "id": "req-1", "requester": "Main agent", "name": "OpenAI API key",
                "kind": "apikey", "purpose": "A job.", "envName": "OPENAI_API_KEY",
                "workspace": "fake-shop", "ref": "ws:a1b2:OPENAI_API_KEY", "replaces": false,
                "replacesLabel": null, "createdAt": 1_797_000_000_000_u64,
                "expiresAt": 4_000_000_000_000_u64
            }] }),
            // Written while the run works, so it is newer than the run.
            "/api/incidents" => json!([{
                "id": "20261222T101500Z-ab12", "kind": "engine-unreachable", "outcome": "not-recovered",
                "createdAt": 4_000_000_000_000_u64, "issueTitle": "t", "issueBody": "b",
                "issueUrl": "https://github.com/mlcyclops/lucidagentide/issues/new",
                "reportPath": "/reports/one.md", "seen": false
            }]),
            "/api/attention?names=app" => json!({ "items": [{
                "seq": 1, "lane_id": "l1", "lane_name": "Triage", "kind": "needs-approval",
                "at": 1_791_467_990_000_u64
            }] }),
            _ => return reply(Ok(r#"{"ok":false}"#.to_owned())),
        };
        reply(Ok(json!({ "ok": true, "data": data }).to_string()));
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, _call: StreamCall) -> EngineStream {
        let (stream, sink) = EngineStream::new();
        lock(&self.sinks).push(sink);
        stream
    }
}

impl Fake {
    fn count(&self, path: &str) -> usize {
        lock(&self.calls).iter().filter(|c| c.path == path).count()
    }

    /// The stream gives up, as the client does after its own re-attach attempts.
    fn lose(&self) {
        let lost = Err(EngineError::Failed("stream lost".into()));
        lock(&self.sinks).last().expect("a stream").finish(lost);
    }

    fn connection(&self, state: &str) {
        let event = ChatEvent::from_value(
            json!({ "type": "connection", "state": state, "message": "Reconnecting" }),
        );
        lock(&self.sinks).last().expect("a stream").push(event);
    }
}

fn harness(engine: Fake, theme: &str, size: Vec2) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(engine));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(0.25)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run_steps(2);
    h
}

fn dark(engine: Fake) -> Harness<'static, Shell> {
    harness(engine, "lucid-dark", WIDE)
}

/// Frames for `secs` seconds of egui time.
fn wait(h: &mut Harness<'static, Shell>, secs: usize) {
    h.run_steps(secs * 4);
}

fn click(h: &mut Harness<'static, Shell>, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_steps(3);
}

fn send(h: &mut Harness<'static, Shell>, prompt: &str) {
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run_steps(2);
    h.get_by_role(Role::MultilineTextInput).type_text(prompt);
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

fn go(h: &mut Harness<'static, Shell>, area: AreaId) {
    // Going to the chat puts the Fleet panel away too.
    let nav = if area == AreaId::Chat {
        Nav::default()
    } else {
        h.state().nav().open(area)
    };
    h.state_mut().set_nav(nav);
    h.run_steps(2);
}

#[test]
fn rail_about_button_opens_about_with_the_engine_version() {
    let mut h = dark(Fake::default());
    wait(&mut h, 1);
    assert!(h.query_by_label("LUCID AGENT IDE").is_none());
    click(&mut h, "About");
    h.get_by_label_contains(&format!("v{VERSION}"));
    assert!(
        h.state().main_rect().is_none(),
        "web views hide under About"
    );
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label_contains(&format!("v{VERSION}")).is_none());
}

#[test]
fn whats_new_shows_once_after_an_upgrade() {
    let engine = Fake {
        upgraded: true,
        ..Fake::default()
    };
    let mut h = dark(engine.clone());
    assert!(h.query_by_label_contains("What's new in LUCID").is_none());
    wait(&mut h, 3);
    h.get_by_label_contains("What's new in LUCID");
    let posts = lock(&engine.calls)
        .iter()
        .filter(|c| c.path == "/api/settings" && c.body.is_some())
        .count();
    assert_eq!(posts, 1, "the version is recorded once");
    h.key_press(Key::Escape);
    wait(&mut h, 3);
    assert!(h.query_by_label_contains("What's new in LUCID").is_none());
}

fn update() -> UpdateState {
    UpdateState::new(UpdatePhase::Download, "2.9.0", 0.4)
}

#[test]
fn update_card_shows_over_the_window() {
    let mut h = dark(Fake::default());
    h.state_mut().set_update_state(Some(update()));
    h.run_steps(3);
    h.get_by_label_contains("Updating to LUCID 2.9.0");
    go(&mut h, AreaId::Fleet);
    h.get_by_label_contains("Updating to LUCID 2.9.0");
}

#[test]
fn bell_shows_in_the_title_bar_and_opens_the_agent() {
    let engine = Fake::default();
    let mut h = dark(engine.clone());
    wait(&mut h, 1);
    click(&mut h, "Needs you: 1 open");
    h.get_by_label_contains("Triage").click();
    h.run_steps(3);
    assert_eq!(h.state().nav(), Nav::default().open(AreaId::Fleet));
    assert_eq!(engine.count("/api/fleet/promote"), 1);
}

/// A turn whose connection drops, then the user looks elsewhere.
fn dropped_turn(engine: &Fake, theme: &str, size: Vec2) -> Harness<'static, Shell> {
    let mut h = harness(engine.clone(), theme, size);
    send(&mut h, "Long task");
    go(&mut h, AreaId::Fleet);
    engine.connection("reconnecting");
    wait(&mut h, 1);
    h
}

#[test]
fn recovery_reattaches_while_another_area_is_open() {
    let engine = Fake::default();
    *lock(&engine.running) = true;
    let mut h = dropped_turn(&engine, "lucid-dark", WIDE);
    wait(&mut h, 3);
    assert_eq!(engine.count("/api/session-health"), 1, "probed from Fleet");
    h.get_by_label("Reconnected to the running turn.");
}

#[test]
fn recovery_restarts_an_unreachable_engine_from_another_area() {
    let engine = Fake::default();
    *lock(&engine.down) = true;
    let mut h = dropped_turn(&engine, "lucid-dark", WIDE);
    let mut asked = None;
    for _ in 0..30 {
        wait(&mut h, 1);
        asked = h.state_mut().take_relaunch();
        if asked.is_some() {
            break;
        }
    }
    let (what, tickets) = asked.expect("a restart was asked for");
    assert_eq!(what, Relaunch::Engine);
    *lock(&engine.down) = false;
    h.state_mut()
        .deliver_relaunch(&tickets, &RelaunchOutcome::Healthy);
    h.run_steps(2);
    h.get_by_label_contains("The engine was restarted");
    wait(&mut h, 3);
    assert!(
        h.query_by_label_contains("The engine was restarted")
            .is_none()
    );
    go(&mut h, AreaId::Chat);
    h.get_by_label("Send");
}

/// A held banner comes back once no run is in flight.
#[test]
fn a_healthy_engine_that_was_left_running_is_not_reported_restarted() {
    let engine = Fake::default();
    *lock(&engine.down) = true;
    let mut h = dropped_turn(&engine, "lucid-dark", WIDE);
    let mut asked = None;
    for _ in 0..30 {
        wait(&mut h, 1);
        asked = h.state_mut().take_relaunch();
        if asked.is_some() {
            break;
        }
    }
    let (_, tickets) = asked.expect("a restart was asked for");
    h.state_mut()
        .deliver_relaunch(&tickets, &RelaunchOutcome::LeftRunning);
    wait(&mut h, 2);
    assert!(
        h.query_by_label_contains("The engine was restarted")
            .is_none()
    );
}

/// The app's file reveal is what "Show report file" runs.
#[test]
fn show_report_file_reveals_through_the_app() {
    let engine = Fake::default();
    *lock(&engine.down) = true;
    let revealed = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&revealed);
    let shell = Shell::new(Box::new(engine.clone())).with_file_reveal(Box::new(move |path| {
        lock(&seen).push(path.to_owned());
        true
    }));
    let mut h = Harness::builder()
        .with_size(WIDE)
        .with_step_dt(0.25)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run_steps(2);
    send(&mut h, "Long task");
    go(&mut h, AreaId::Fleet);
    engine.connection("failed");
    engine.lose();
    wait(&mut h, 1);
    go(&mut h, AreaId::Chat);
    assert!(
        h.query_by_label("Reconnect").is_none(),
        "the banner is held while the run works"
    );
    go(&mut h, AreaId::Fleet);
    for _ in 0..30 {
        wait(&mut h, 1);
        if let Some((_, tickets)) = h.state_mut().take_relaunch() {
            h.state_mut()
                .deliver_relaunch(&tickets, &RelaunchOutcome::TooManyRestarts);
            break;
        }
    }
    wait(&mut h, 2);
    h.get_by_label_contains("It was already restarted less than a minute ago");
    go(&mut h, AreaId::Chat);
    h.get_by_label("Reconnect");
    click(&mut h, "Submit report");
    click(&mut h, "Show report file");
    assert_eq!(*lock(&revealed), ["/reports/one.md"]);
}

fn still(results: &mut SnapshotResults, h: &mut Harness<'static, Shell>, name: &str) {
    let report = audit_harness(h);
    assert!(report.is_clean(), "{name}: {report:?}");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(EVIDENCE));
    results.extend_harness(h);
}

#[test]
fn mounted_stills() {
    let mut results = SnapshotResults::new();
    for theme in ["lucid-dark", "lucid-light"] {
        for (width, size) in [("wide", WIDE), ("narrow", NARROW)] {
            let name = |row: &str| format!("{row}-{theme}-{width}-after");

            let mut h = harness(Fake::default(), theme, size);
            wait(&mut h, 1);
            still(&mut results, &mut h, &name("APPA-032-mounted-bell"));
            click(&mut h, "About");
            still(&mut results, &mut h, &name("SHELL-300-mounted-about"));

            let upgraded = Fake {
                upgraded: true,
                ..Fake::default()
            };
            let mut h = harness(upgraded, theme, size);
            wait(&mut h, 3);
            still(&mut results, &mut h, &name("SHELL-306-mounted-whats-new"));

            let mut h = harness(Fake::default(), theme, size);
            h.state_mut().set_update_state(Some(update()));
            h.run_steps(3);
            still(&mut results, &mut h, &name("SHELL-310-mounted-update-card"));

            let engine = Fake::default();
            *lock(&engine.running) = true;
            let mut h = dropped_turn(&engine, theme, size);
            wait(&mut h, 3);
            go(&mut h, AreaId::Chat);
            still(
                &mut results,
                &mut h,
                &name("WORKSPACE-633-mounted-recovery"),
            );
        }
    }
}

#[test]
fn a_secret_request_hides_web_views() {
    let engine = Fake::default();
    let mut h = dark(engine.clone());
    go(&mut h, AreaId::Preview);
    assert!(h.state().main_rect().is_some(), "main area is free");
    *lock(&engine.secret) = true;
    // No turn runs, so the pending list is read less often.
    wait(&mut h, 16);
    h.get_by_label("A secret is needed");
    assert!(h.state().main_rect().is_none());
}

/// SETTINGS-149: a request that ended while Settings is open says so.
#[test]
fn an_ended_secret_request_toasts_over_settings() {
    let engine = Fake::default();
    let mut h = dark(engine.clone());
    go(&mut h, AreaId::Settings);
    *lock(&engine.secret) = true;
    // No turn runs, so the pending list is read less often.
    wait(&mut h, 16);
    h.get_by_label("A secret is needed");
    *lock(&engine.secret) = false;
    wait(&mut h, 4);
    assert!(h.query_by_label("A secret is needed").is_none());
    assert!(
        h.query_all_by_label_contains("Secret request ended")
            .count()
            > 0
    );
}

/// Escape answers the secret dialog only: the add form under it stays.
#[test]
fn escape_on_the_secret_dialog_keeps_the_form_under_it() {
    let engine = Fake::default();
    let mut h = dark(engine.clone());
    go(&mut h, AreaId::Settings);
    click(&mut h, "Models & providers");
    for label in ["Local Providers", "Add a local provider"] {
        h.get_by_role_and_label(Role::Button, label).scroll_to_me();
        h.run_steps(12);
        click(&mut h, label);
    }
    h.get_by_label("Add provider");
    *lock(&engine.secret) = true;
    // No turn runs, so the pending list is read less often.
    wait(&mut h, 16);
    h.get_by_label("A secret is needed");
    *lock(&engine.secret) = false;
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(
        h.query_by_label("A secret is needed").is_none(),
        "dialog closed"
    );
    h.get_by_label("Add provider");
}

/// A new version this install does not replace itself: what the card says, what a press gives back, and
/// that it leaves the message box free.
fn available() -> UpdateState {
    let mut s = UpdateState::new(UpdatePhase::Available, "2.9.0", 0.0);
    s.detail = Some(
        "Your package manager owns this install. Download the new .deb and install it: sudo apt install ./<file>.deb"
            .to_owned(),
    );
    s.choices = vec!["Open download page".to_owned(), "Later".to_owned()];
    s
}

/// The Ready card as the updater fills it with an idle agent.
fn ready() -> UpdateState {
    let mut s = UpdateState::new(UpdatePhase::Ready, "2.9.0", 1.0);
    s.detail = Some("Idle, doing nothing (1): \"Docs\".\n\nStopping keeps each agent's transcript; Respawn brings it back.".to_owned());
    s.choices = vec![
        "Stop 1 idle or stuck agent and restart".to_owned(),
        "Restart and keep every agent".to_owned(),
        "Later".to_owned(),
    ];
    s
}

#[test]
fn an_update_card_gives_the_press_back_and_stays_off_the_message_box() {
    let mut h = harness(Fake::default(), "lucid-dark", NARROW);
    h.state_mut().set_update_state(Some(available()));
    h.run_steps(3);
    h.get_by_label_contains("LUCID 2.9.0 is available");
    assert!(
        h.query_by_label("Update progress").is_none(),
        "nothing is downloading"
    );
    let composer = h.get_by_role(Role::MultilineTextInput).rect();
    let button = h.get_by_role_and_label(Role::Button, "Open download page");
    assert!(
        !button.rect().intersects(composer),
        "the card lies on the message box"
    );
    button.click();
    h.run_steps(2);
    assert_eq!(
        h.state_mut().take_update_choice(),
        Some(("2.9.0".to_owned(), 0))
    );
    assert_eq!(h.state_mut().take_update_choice(), None);
}

#[test]
fn about_offers_the_check_only_when_updates_are_checked() {
    let mut h = dark(Fake::default());
    wait(&mut h, 1);
    click(&mut h, "About");
    assert!(h.query_by_label("Check for updates").is_none());
    h.state_mut().allow_update_checks();
    h.run_steps(2);
    click(&mut h, "Check for updates");
    assert!(h.state_mut().take_update_check());
    assert!(!h.state_mut().take_update_check());
}

/// An install closes the window; "Stay" at the question must be heard, once.
#[test]
fn stay_at_the_close_question_is_told_to_the_app() {
    let mut h = dark(Fake::default());
    send(&mut h, "Long task");
    h.input_mut()
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .events
        .push(egui::ViewportEvent::Close);
    h.run_steps(3);
    h.get_by_label("Close LUCID?");
    assert!(!h.state_mut().take_stayed(), "nothing was answered yet");
    click(&mut h, "Stay");
    assert!(h.state_mut().take_stayed());
    assert!(!h.state_mut().take_stayed());
}

#[test]
fn update_stills() {
    let mut results = SnapshotResults::new();
    for theme in ["lucid-dark", "lucid-light"] {
        for (width, size) in [("wide", WIDE), ("narrow", NARROW)] {
            let name = |row: &str, when: &str| format!("{row}-{theme}-{width}-{when}");

            let mut h = harness(Fake::default(), theme, size);
            wait(&mut h, 1);
            still(
                &mut results,
                &mut h,
                &name("SHELL-312-update-card", "before"),
            );
            h.state_mut().set_update_state(Some(ready()));
            h.run_steps(3);
            still(
                &mut results,
                &mut h,
                &name("SHELL-312-update-card", "after"),
            );
            h.state_mut().set_update_state(Some(available()));
            h.run_steps(3);
            still(
                &mut results,
                &mut h,
                &name("SHELL-314-update-by-hand", "after"),
            );
        }
    }
}
