// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Hosting a view-only Session Share (`desktop/renderer/app.ts` `openSharePanel`), driven through
//! the `remote` area against a fake engine (COLLAB-031, 050, 052..055, 072, 073, 075..078, 117).

use std::sync::{Arc, Mutex, PoisonError};

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::{Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, Requests};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use lucid_ui_kit::widgets::ToastStack;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);
const PHONE: &str = "https://192.168.1.5:8790/#room1.k3yk3yk3yk3yk3yk3yk3y";
/// The driving link of a browser; a view-only invite must never offer it.
const DRIVE: &str = "https://192.168.1.5:8790/#room1.k3yk3yk3yk3yk3yk3yk3y.wr1te";
const DESKTOP: &str = "wss://192.168.1.5:8790/r/room1.k3yk3yk3yk3yk3yk3yk3y";

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Held(EngineReply, String);

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Held")
    }
}

/// The managed policy of "Host the relay here".
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Policy {
    #[default]
    Open,
    Locked,
    Forbidden,
}

/// What the fake engine holds.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent switches of a fake"
)]
#[derive(Debug, Default)]
struct World {
    /// The engine is not running.
    down: bool,
    /// The configured relay URL.
    relay: Option<String>,
    gated: bool,
    live: bool,
    /// The embedded relay runs.
    hosting: bool,
    policy: Policy,
    /// `error` of a refused "host here".
    refuse_serve: Option<&'static str>,
    /// Overrides the phone link of a live share.
    phone: Option<String>,
    guests: Vec<(&'static str, &'static str)>,
    /// `error` of a refused start.
    refuse_start: Option<&'static str>,
    /// The path that answers HTTP 500.
    broken: Option<&'static str>,
    /// Keep the next answer of this path instead of giving it.
    hold: Option<&'static str>,
    held: Vec<Held>,
    calls: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default)]
struct Fake(Arc<Mutex<World>>);

impl World {
    fn serve_json(&self) -> String {
        let running = if self.hosting {
            r#""running":true,"hostname":"192.168.1.5","port":8790,"wsBase":"ws://192.168.1.5:8790""#
        } else {
            r#""running":false"#
        };
        format!(
            r#"{{{running},"rooms":0,"addresses":[{{"address":"192.168.1.5","family":"IPv4","kind":"lan","label":"192.168.1.5 - your network (en0)"}},{{"address":"100.64.0.2","family":"IPv4","kind":"vpn","label":"100.64.0.2 - VPN (utun3)"}},{{"address":"127.0.0.1","family":"IPv4","kind":"loopback","label":"127.0.0.1 - this machine only"}}],"managed":{{"locked":{},"allowServe":{},"org":"Acme"}}}}"#,
            self.policy == Policy::Locked,
            self.policy != Policy::Forbidden,
        )
    }

    fn relay_json(&self) -> String {
        if self.hosting {
            return r#"{"wsBase":"ws://192.168.1.5:8790","httpBase":"http://192.168.1.5:8790","label":"this device (embedded relay)","source":"embedded","gated":false}"#.to_owned();
        }
        self.relay.as_ref().map_or_else(
            || "null".to_owned(),
            |url| {
                format!(
                    r#"{{"wsBase":"{url}","httpBase":"{url}","label":"192.168.1.5:8790","source":"self-hosted","gated":{}}}"#,
                    self.gated
                )
            },
        )
    }

    /// A status, start or stop answer; only a status names the `relay`.
    fn share_json(&self, relay: Option<String>) -> String {
        let relay = relay.map_or_else(String::new, |r| format!(r#","relay":{r}"#));
        if !self.live {
            return format!(r#"{{"active":false,"participantCount":0,"participants":[]{relay}}}"#);
        }
        let guests: Vec<String> = self
            .guests
            .iter()
            .map(|(n, a)| format!(r#"{{"name":"{n}","access":"{a}"}}"#))
            .collect();
        let phone = self.phone.as_deref().unwrap_or(PHONE);
        format!(
            r#"{{"active":true,"roomId":"room1","viewLink":"{DESKTOP}","browserLink":"{DRIVE}","browserViewLink":"{phone}","relayLabel":"192.168.1.5:8790","relaySource":"self-hosted","allowEdit":false,"participantCount":{},"participants":[{}]{relay}}}"#,
            guests.len(),
            guests.join(",")
        )
    }
}

fn envelope(data: &str) -> String {
    format!(r#"{{"ok":true,"data":{data}}}"#)
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let body = call.body.clone().unwrap_or_default();
        let mut w = lock(&self.0);
        w.calls.push((call.path.clone(), body.clone()));
        let answer = match call.path.as_str() {
            path if w.broken == Some(path) => Err(EngineError::Failed("HTTP 500".into())),
            "/api/collab/status" => Ok(envelope(&w.share_json(Some(w.relay_json())))),
            "/api/collab/start" => Ok(if let Some(why) = w.refuse_start {
                format!(r#"{{"ok":false,"error":"{why}"}}"#)
            } else {
                w.live = true;
                envelope(&w.share_json(None))
            }),
            "/api/collab/stop" => {
                w.live = false;
                Ok(envelope(&w.share_json(None)))
            }
            "/api/collab/relay/status" => Ok(envelope(&w.serve_json())),
            "/api/collab/relay/serve" => Ok(if let Some(why) = w.refuse_serve {
                format!(r#"{{"ok":false,"error":"{why}"}}"#)
            } else {
                let v: serde_json::Value = serde_json::from_str(&body).expect("serve body");
                w.hosting = v["enabled"].as_bool().expect("enabled");
                envelope(&w.serve_json())
            }),
            "/api/collab/relay" => {
                let v: serde_json::Value = serde_json::from_str(&body).expect("relay body");
                let url = v["url"].as_str().expect("url");
                w.relay = (!url.is_empty()).then(|| url.to_owned());
                Ok(envelope(&format!(r#"{{"relay":{}}}"#, w.relay_json())))
            }
            other => Err(EngineError::Failed(format!("unexpected {other}"))),
        };
        if w.hold == Some(call.path.as_str())
            && let Ok(body) = &answer
        {
            w.hold = None;
            w.held.push(Held(reply, body.clone()));
            return;
        }
        drop(w);
        reply(answer);
    }

    fn is_running(&self) -> bool {
        !lock(&self.0).down
    }
}

impl Fake {
    fn with(change: impl FnOnce(&mut World)) -> Self {
        let fake = Self::default();
        change(&mut lock(&fake.0));
        fake
    }

    fn configured() -> Self {
        Self::with(|w| w.relay = Some("wss://192.168.1.5:8790".to_owned()))
    }

    fn live() -> Self {
        let fake = Self::configured();
        {
            let mut w = lock(&fake.0);
            w.live = true;
            w.guests = vec![("Priya", "view")];
        }
        fake
    }

    fn sent(&self, path: &str) -> Vec<String> {
        lock(&self.0)
            .calls
            .iter()
            .filter(|(p, _)| p == path)
            .map(|(_, b)| b.clone())
            .collect()
    }
}

struct State {
    area: Box<dyn Area>,
    requests: Requests,
    toasts: ToastStack,
    said: Vec<String>,
    engine: Fake,
    palette: &'static Palette,
}

fn harness_at(engine: Fake, theme_id: &str, size: Vec2) -> Harness<'static, State> {
    let state = State {
        area: lucid_ui::areas::create(lucid_ui::areas::AreaId::Remote),
        requests: Requests::default(),
        toasts: ToastStack::default(),
        said: Vec::new(),
        engine,
        palette: theme::palette(theme_id).expect("theme"),
    };
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(0.05)
        .build_ui_state(
            |ui, s: &mut State| {
                theme::apply(ui.ctx(), s.palette);
                let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
                s.area.background(&ctx);
                egui::CentralPanel::default().show(ui, |ui| s.area.ui(ui, &ctx));
                for t in s.requests.take_toasts() {
                    s.said.push(format!("{t:?}"));
                    s.toasts.push(t);
                }
                s.toasts.show(ui.ctx(), s.palette);
            },
            state,
        );
    h.run_steps(4);
    h
}

fn harness(engine: Fake) -> Harness<'static, State> {
    harness_at(engine, "lucid-dark", WIDE)
}

fn click(h: &mut Harness<'static, State>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(4);
}

fn has(h: &Harness<'static, State>, label: &str) -> bool {
    h.query_by_label(label).is_some()
}

/// Runs past the next roster poll.
fn next_poll(h: &mut Harness<'static, State>) {
    h.run_steps(55);
}

fn said(h: &Harness<'static, State>, part: &str) -> bool {
    h.state().said.iter().any(|t| t.contains(part))
}

fn type_url(h: &mut Harness<'static, State>, url: &str) {
    h.get_by_role_and_label(Role::TextInput, "Self-hosted relay URL")
        .focus();
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, "Self-hosted relay URL")
        .type_text(url);
    h.run_steps(2);
}

/// Toasts float over the screen; leave them out of what the next step reads.
fn dismiss(h: &mut Harness<'static, State>) {
    h.state_mut().toasts = ToastStack::default();
    h.run_steps(2);
}

#[test]
fn without_a_relay_there_is_only_setup_and_it_checks_the_url() {
    let engine = Fake::default();
    let mut h = harness(engine.clone());
    assert!(!has(&h, "Start sharing"));
    click(&mut h, "Save relay");
    assert!(has(
        &h,
        "Enter a self-hosted wss:// URL, or tick the public relay."
    ));
    type_url(&mut h, "https://relay.example");
    click(&mut h, "Save relay");
    assert!(has(
        &h,
        "The relay URL must start with wss:// (or ws:// for a local test)."
    ));
    assert_eq!(engine.sent("/api/collab/relay"), Vec::<String>::new());
}

#[test]
fn saving_a_relay_makes_it_ready_to_share() {
    let engine = Fake::default();
    let mut h = harness(engine.clone());
    type_url(&mut h, "wss://192.168.1.5:8790");
    click(&mut h, "Save relay");
    let sent: serde_json::Value =
        serde_json::from_str(&engine.sent("/api/collab/relay")[0]).expect("json");
    assert_eq!(
        sent,
        serde_json::json!({"url": "wss://192.168.1.5:8790", "publicOptIn": false})
    );
    assert!(has(&h, "Relay ready: 192.168.1.5:8790"));
    assert!(has(&h, "self-hosted relay"));
    click(&mut h, "Change relay");
    assert!(has(&h, "Save relay"));
    click(&mut h, "Keep current relay");
    assert!(has(&h, "Start sharing"));
}

#[test]
fn start_shows_the_links_and_copy_puts_each_on_the_clipboard() {
    let engine = Fake::configured();
    let mut h = harness(engine.clone());
    click(&mut h, "Start sharing");
    assert_eq!(engine.sent("/api/collab/start"), [r#"{"allowEdit":false}"#]);
    assert!(said(&h, "Sharing started"));
    assert!(has(&h, "Live \u{b7} 192.168.1.5:8790"));
    assert!(has(&h, PHONE) && has(&h, DESKTOP));
    // The view-only invite is the view link, never the one that drives.
    assert!(!has(&h, DRIVE));
    // A LAN relay: the phone must be on the same network.
    assert!(has(
        &h,
        "This is a local-network address, so it opens only on a phone on the same Wi-Fi / VPN."
    ));
    dismiss(&mut h);
    for (button, link) in [("Copy phone link", PHONE), ("Copy desktop link", DESKTOP)] {
        h.get_by_label(button).click();
        h.step();
        assert!(
            h.output()
                .platform_output
                .commands
                .iter()
                .any(|c| matches!(c, egui::OutputCommand::CopyText(t) if t == link)),
            "{button}"
        );
        h.run_steps(2);
    }
    assert!(said(&h, "Invite link \u{b7} desktop link copied"));
}

#[test]
fn the_roster_follows_the_engine() {
    let engine = Fake::live();
    let mut h = harness(engine.clone());
    assert!(has(&h, "Participants (1)") && has(&h, "Priya \u{b7} view"));
    lock(&engine.0).guests.clear();
    next_poll(&mut h);
    assert!(has(&h, "Participants (0)"));
    assert!(has(&h, "Waiting for someone to join\u{2026}"));
}

#[test]
fn a_refused_start_says_why_and_stays_idle() {
    let engine = Fake::configured();
    lock(&engine.0).refuse_start = Some("no collaboration relay is configured");
    let mut h = harness(engine);
    click(&mut h, "Start sharing");
    assert!(said(&h, "Couldn't start sharing"));
    assert!(said(&h, "no collaboration relay is configured"));
    assert!(has(&h, "Start sharing") && !has(&h, "Stop sharing"));
}

#[test]
fn the_share_shows_as_stopped_only_when_the_engine_stopped_it() {
    let engine = Fake::live();
    lock(&engine.0).broken = Some("/api/collab/stop");
    let mut h = harness(engine.clone());
    click(&mut h, "Stop sharing");
    assert!(said(&h, "The share may still be live."));
    assert!(has(&h, "Stop sharing") && has(&h, PHONE));
    dismiss(&mut h);
    lock(&engine.0).broken = None;
    click(&mut h, "Stop sharing");
    assert!(said(&h, "Sharing stopped"));
    assert!(has(&h, "Start sharing") && !has(&h, PHONE));
}

#[test]
fn a_status_asked_before_stop_does_not_bring_the_share_back() {
    let engine = Fake::live();
    let mut h = harness(engine.clone());
    lock(&engine.0).hold = Some("/api/collab/status");
    next_poll(&mut h);
    let held = lock(&engine.0).held.pop().expect("a held status");
    click(&mut h, "Stop sharing");
    assert!(has(&h, "Start sharing"));
    let Held(reply, live_answer) = held;
    reply(Ok(live_answer));
    h.run_steps(2);
    assert!(has(&h, "Start sharing") && !has(&h, "Stop sharing"));
}

#[test]
fn an_unread_status_keeps_a_live_share_and_offers_no_start() {
    let engine = Fake::live();
    let mut h = harness(engine.clone());
    lock(&engine.0).broken = Some("/api/collab/status");
    next_poll(&mut h);
    assert!(has(
        &h,
        "Couldn't reach the engine; the share may still be live."
    ));
    assert!(has(&h, "Stop sharing"));

    let idle = Fake::configured();
    lock(&idle.0).broken = Some("/api/collab/status");
    let h = harness(idle);
    assert!(!has(&h, "Start sharing"));
}

#[test]
fn a_gated_relay_offers_no_start() {
    let engine = Fake::configured();
    lock(&engine.0).gated = true;
    let h = harness(engine);
    assert!(!has(&h, "Start sharing"));
    assert!(has(&h, "Change relay"));
}

#[test]
fn start_shows_its_progress_until_the_engine_answers() {
    let engine = Fake::configured();
    lock(&engine.0).hold = Some("/api/collab/start");
    let mut h = harness(engine.clone());
    click(&mut h, "Start sharing");
    assert!(has(&h, "Opening the room\u{2026}"));
    assert!(has(
        &h,
        "Connecting to 192.168.1.5:8790 and minting your invite"
    ));
    click(&mut h, "Start sharing");
    assert_eq!(engine.sent("/api/collab/start").len(), 1);
}

const TOGGLE: &str =
    "Host the relay on this device - no third party ever touches your session, even encrypted.";
const QR: &str = "QR code of the phone link";

fn open_host(h: &mut Harness<'static, State>) {
    click(h, "Host the relay here");
    // The section opens with an animation.
    h.run_steps(10);
    h.remove_cursor();
    h.run_steps(2);
}

fn open_picker(h: &mut Harness<'static, State>) {
    h.get_by_role_and_label(Role::ComboBox, "Bind address")
        .click();
    h.run_steps(3);
}

fn replace_text(h: &mut Harness<'static, State>, field: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, field).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.get_by_role_and_label(Role::TextInput, field)
        .type_text(text);
    h.run_steps(2);
}

#[test]
fn hosting_here_binds_the_first_routable_address_and_becomes_the_relay() {
    let engine = Fake::default();
    let mut h = harness(engine.clone());
    open_host(&mut h);
    click(&mut h, TOGGLE);
    let sent: serde_json::Value =
        serde_json::from_str(&engine.sent("/api/collab/relay/serve")[0]).expect("json");
    assert_eq!(
        sent,
        serde_json::json!({"enabled": true, "host": "192.168.1.5", "port": 8790})
    );
    assert!(said(&h, "Relay hosting on this device"));
    assert!(said(&h, "Live on 192.168.1.5:8790 - new shares use it."));
    assert!(has(&h, "Relay ready: this device (embedded relay)"));
    assert!(has(
        &h,
        "Relay live on 192.168.1.5:8790 \u{b7} new shares use this device."
    ));
    dismiss(&mut h);
    click(&mut h, TOGGLE);
    assert!(engine.sent("/api/collab/relay/serve")[1].contains("\"enabled\":false"));
    assert!(!has(&h, "Relay ready: this device (embedded relay)"));
    assert!(has(&h, "Save relay"));
}

#[test]
fn a_custom_address_takes_the_keyboard_and_a_bad_port_is_refused() {
    let engine = Fake::default();
    let mut h = harness(engine.clone());
    open_host(&mut h);
    h.get_by_role_and_label(Role::ComboBox, "Bind address")
        .click();
    h.run_steps(3);
    click(&mut h, "Custom address\u{2026}");
    assert!(
        h.get_by_role_and_label(Role::TextInput, "Custom bind address")
            .is_focused()
    );
    h.get_by_role_and_label(Role::TextInput, "Custom bind address")
        .type_text("0.0.0.0");
    h.run_steps(2);
    replace_text(&mut h, "Port", "70000");
    click(&mut h, TOGGLE);
    assert!(has(&h, "Enter a port from 1 to 65535."));
    assert_eq!(engine.sent("/api/collab/relay/serve"), Vec::<String>::new());
    replace_text(&mut h, "Port", "9000");
    click(&mut h, TOGGLE);
    let sent: serde_json::Value =
        serde_json::from_str(&engine.sent("/api/collab/relay/serve")[0]).expect("json");
    assert_eq!(
        sent,
        serde_json::json!({"enabled": true, "host": "0.0.0.0", "port": 9000})
    );
}

#[test]
fn managed_policy_hides_or_locks_the_toggle() {
    let forbidden = Fake::with(|w| w.policy = Policy::Forbidden);
    let mut h = harness(forbidden);
    open_host(&mut h);
    assert!(has(
        &h,
        "Hosting a relay on this device is disabled by Acme."
    ));
    assert!(!has(&h, TOGGLE));

    let locked = Fake::with(|w| w.policy = Policy::Locked);
    let mut h = harness(locked.clone());
    open_host(&mut h);
    click(&mut h, TOGGLE);
    assert!(has(&h, "Managed by Acme"));
    assert_eq!(locked.sent("/api/collab/relay/serve"), Vec::<String>::new());
}

#[test]
fn a_refused_bind_says_why_and_the_toggle_stays_off() {
    let engine = Fake::with(|w| w.refuse_serve = Some("relay bind refused: not allowlisted"));
    let mut h = harness(engine);
    open_host(&mut h);
    click(&mut h, TOGGLE);
    assert!(said(&h, "Couldn't host the relay"));
    assert!(said(&h, "relay bind refused: not allowlisted"));
    assert!(has(&h, "Reachable at"));
}

#[test]
fn a_live_share_draws_a_qr_code_only_for_a_phone_link_that_fits() {
    let h = harness(Fake::live());
    assert!(has(&h, QR));
    assert!(has(&h, "Scan with a phone on the same Wi-Fi / VPN"));
    assert!(!has(&h, "Host the relay here"));

    let public = Fake::live();
    lock(&public.0).phone = Some("https://relay.example/#room1.key".to_owned());
    let h = harness(public);
    assert!(has(&h, QR) && has(&h, "Scan with your phone camera"));

    let huge = Fake::live();
    lock(&huge.0).phone = Some(format!("https://relay.example/#{}", "k".repeat(400)));
    let h = harness(huge);
    assert!(!has(&h, QR));
    assert!(!has(&h, "Scan with your phone camera"));
}

#[test]
fn hosting_here_while_changing_the_relay_offers_start() {
    let engine = Fake::configured();
    let mut h = harness(engine);
    click(&mut h, "Change relay");
    open_host(&mut h);
    click(&mut h, TOGGLE);
    assert!(has(&h, "Start sharing") && !has(&h, "Save relay"));
}

#[test]
fn a_bad_port_does_not_block_turning_the_relay_off() {
    let engine = Fake::default();
    let mut h = harness(engine.clone());
    open_host(&mut h);
    replace_text(&mut h, "Port", "70000");
    // Another window turned hosting on; the port field is gone.
    lock(&engine.0).hosting = true;
    next_poll(&mut h);
    click(&mut h, TOGGLE);
    let sent = engine.sent("/api/collab/relay/serve");
    assert!(
        sent.len() == 1 && sent[0].contains("\"enabled\":false"),
        "{sent:?}"
    );
}

#[test]
fn the_address_fields_wait_for_the_engine() {
    let engine = Fake::default();
    lock(&engine.0).hold = Some("/api/collab/relay/serve");
    let mut h = harness(engine);
    open_host(&mut h);
    click(&mut h, TOGGLE);
    assert!(
        h.get_by_role_and_label(Role::TextInput, "Port")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn the_picker_offers_the_network_the_vpn_and_this_machine() {
    let mut h = harness(Fake::default());
    open_host(&mut h);
    open_picker(&mut h);
    for label in [
        "192.168.1.5 - your network (en0)",
        "100.64.0.2 - VPN (utun3)",
        "127.0.0.1 - this machine only",
    ] {
        assert!(h.query_all_by_label(label).next().is_some(), "{label}");
    }
}

#[test]
fn stop_is_in_view_beside_the_live_line_on_a_narrow_window() {
    let h = harness_at(Fake::live(), "lucid-dark", NARROW);
    let stop = h.get_by_label("Stop sharing").rect();
    let live = h.get_by_label("Live \u{b7} 192.168.1.5:8790").rect();
    assert!(stop.bottom() <= NARROW.y, "{stop:?}");
    assert!(
        stop.y_range().contains(live.center().y),
        "{stop:?} {live:?}"
    );
}

#[test]
fn a_reply_that_has_not_landed_keeps_the_links_out_of_debug() {
    for path in ["/api/collab/start", "/api/collab/status"] {
        let engine = Fake::configured();
        let mut h = harness(engine.clone());
        lock(&engine.0).live = path.ends_with("status");
        lock(&engine.0).hold = Some(path);
        if path.ends_with("start") {
            click(&mut h, "Start sharing");
        } else {
            next_poll(&mut h);
        }
        let Held(reply, body) = lock(&engine.0).held.pop().expect("a held reply");
        assert!(body.contains("k3yk3y"));
        reply(Ok(body));
        let debug = format!("{:?}", h.state().area);
        assert!(!debug.contains("k3yk3y"), "{path}: {debug}");
    }
}

#[test]
fn an_engine_restart_drops_the_old_links() {
    let engine = Fake::live();
    let mut h = harness(engine.clone());
    assert!(has(&h, PHONE));
    lock(&engine.0).down = true;
    h.run_steps(2);
    {
        let mut w = lock(&engine.0);
        w.down = false;
        w.live = false;
        w.hold = Some("/api/collab/status");
    }
    h.run_steps(2);
    assert!(!has(&h, PHONE) && !has(&h, "Stop sharing"));
    assert!(has(&h, "Loading\u{2026}"));
}

#[test]
fn an_engine_restart_drops_what_the_relay_said() {
    let engine = Fake::default();
    lock(&engine.0).hosting = true;
    let mut h = harness(engine.clone());
    open_host(&mut h);
    lock(&engine.0).down = true;
    h.run_steps(2);
    {
        let mut w = lock(&engine.0);
        w.down = false;
        w.hold = Some("/api/collab/relay/status");
    }
    h.run_steps(2);
    assert!(!has(&h, "Host the relay here"));
}

/// After stills in both themes and both widths, with the layout audit.
fn stills(row: &str, engine: fn() -> Fake, arrange: fn(&mut Harness<'static, State>)) {
    let mut results = SnapshotResults::new();
    for theme_id in ["lucid-dark", "lucid-light"] {
        for (size, tag) in [(WIDE, "wide"), (NARROW, "narrow")] {
            let mut h = harness_at(engine(), theme_id, size);
            arrange(&mut h);
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{row} {theme_id} {tag}: {report:?}");
            let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
            h.snapshot_options(
                format!("{row}-after-{theme_id}-{tag}"),
                &SnapshotOptions::new().output_path(out),
            );
            results.extend(h.take_snapshot_results());
        }
    }
}

#[test]
fn stills_of_relay_setup() {
    stills("COLLAB-073", Fake::default, |_| {});
}

#[test]
fn stills_of_a_ready_share() {
    stills("COLLAB-077", Fake::configured, |_| {});
}

#[test]
fn stills_of_a_live_share() {
    stills("COLLAB-076", Fake::live, |_| {});
}

#[test]
fn stills_of_hosting_here() {
    stills("COLLAB-117", Fake::default, |h| {
        open_host(h);
        open_picker(h);
    });
}

#[test]
fn stills_of_a_running_relay() {
    stills("APPD-097", Fake::default, |h| {
        open_host(h);
        click(h, TOGGLE);
    });
}
