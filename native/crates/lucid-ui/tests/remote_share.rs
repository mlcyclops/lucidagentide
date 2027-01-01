// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Hosting a Session Share in its dock (`desktop/renderer/app.ts` `openSharePanel`), driven through
//! the `remote` area against a fake engine (COLLAB-031, 050, 052..055, 072, 073, 075..078, 117).

use std::sync::{Arc, Mutex, PoisonError};

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::remote::OpenShare;
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, MemPrefs, Requests, ShellEvent,
};
use lucid_ui_kit::audit::{AuditReport, audit_harness, report_card};
use lucid_ui_kit::theme::{self, Palette};
use lucid_ui_kit::widgets::ToastStack;

/// [`audit_harness`], with the boxes of the notes that say why sharing is off.
fn audit_noted(h: &Harness<'_, State>) -> AuditReport {
    for n in h.query_all_by_label("Why sharing is off") {
        let rect = n.rect();
        // A group of its own: notes are not rows of one list.
        report_card(&h.ctx, "share note", rect, &format!("{rect:?}"), None);
    }
    audit_harness(h)
}

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);
const PHONE: &str = "https://192.168.1.5:8790/#room1.k3yk3yk3yk3yk3yk3yk3y";
/// The driving link of a browser; a view-only invite must never offer it.
const DRIVE: &str = "https://192.168.1.5:8790/#room1.k3yk3yk3yk3yk3yk3yk3y.wr1te";
const DESKTOP: &str = "wss://192.168.1.5:8790/r/room1.k3yk3yk3yk3yk3yk3yk3y";
/// The driving link of another LUCID.
const DESKTOP_DRIVE: &str = "wss://192.168.1.5:8790/r/room1.k3yk3yk3yk3yk3yk3yk3y.wr1te";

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
    /// Guests may drive the live share.
    edit: bool,
    /// The embedded relay runs.
    hosting: bool,
    policy: Policy,
    /// `error` of a refused "host here".
    refuse_serve: Option<&'static str>,
    /// Overrides the phone link of a live share.
    phone: Option<String>,
    guests: Vec<(&'static str, &'static str)>,
    /// The status's `relayRefused`, as JSON; a refused relay is not named.
    refused: Option<&'static str>,
    /// The main chat runs in full auto.
    full_auto: bool,
    /// The status's `shareEnded`.
    ended: Option<&'static str>,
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
            r#"{{"active":true,"roomId":"room1","viewLink":"{DESKTOP}","fullLink":"{DESKTOP_DRIVE}","browserLink":"{DRIVE}","browserViewLink":"{phone}","relayLabel":"192.168.1.5:8790","relaySource":"self-hosted","allowEdit":{},"participantCount":{},"participants":[{}]{relay}}}"#,
            self.edit,
            guests.len(),
            guests.join(",")
        )
    }
}

impl World {
    fn status_json(&self) -> String {
        let relay = if self.refused.is_some() {
            "null".to_owned()
        } else {
            self.relay_json()
        };
        let mut out = self.share_json(Some(relay));
        for (key, value) in [("relayRefused", self.refused), ("shareEnded", self.ended)] {
            if let Some(v) = value {
                out.pop();
                out = format!(r#"{out},"{key}":{v}}}"#);
            }
        }
        out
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
            "/api/modes" => {
                let ui = if w.full_auto { "auto" } else { "agent" };
                Ok(envelope(&format!(
                    r#"{{"ui":"{ui}","fullAuto":{{"guests":true}}}}"#
                )))
            }
            "/api/collab/guest-auto" => Ok(envelope(r#"{"guests":false}"#)),
            "/api/collab/status" => Ok(envelope(&w.status_json())),
            "/api/collab/start" => Ok(if let Some(why) = w.refuse_start {
                format!(r#"{{"ok":false,"error":"{why}"}}"#)
            } else {
                let v: serde_json::Value = serde_json::from_str(&body).expect("start body");
                w.live = true;
                w.edit = v["allowEdit"].as_bool().expect("allowEdit");
                envelope(&w.share_json(None))
            }),
            "/api/collab/guest-inbox" => Ok(envelope(
                r#"{"prompt":null,"abort":false,"model":null,"workspace":null}"#,
            )),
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
    prefs: MemPrefs,
    docks: Vec<egui::Rect>,
    toasts: ToastStack,
    said: Vec<String>,
    engine: Fake,
    palette: &'static Palette,
}

fn harness_at(engine: Fake, theme_id: &str, size: Vec2) -> Harness<'static, State> {
    harness_with(engine, theme_id, size, MemPrefs::default())
}

fn harness_with(
    engine: Fake,
    theme_id: &str,
    size: Vec2,
    prefs: MemPrefs,
) -> Harness<'static, State> {
    let state = State {
        area: lucid_ui::areas::create(lucid_ui::areas::AreaId::Remote),
        requests: Requests::default(),
        prefs,
        docks: Vec::new(),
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
                let time = ui.input(|i| i.time);
                let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine)
                    .with_prefs(&s.prefs)
                    .with_time(time);
                for e in s.requests.take_events() {
                    s.area.on_event(&e, &ctx);
                }
                let window = ui.max_rect();
                s.docks = s.area.docks_ui(ui, window, &ctx);
                let bar = window.with_min_y(window.bottom() - 30.0);
                ui.painter()
                    .rect_filled(window, 0.0, s.palette.color("bg-0").expect("a color"));
                let bar = egui::UiBuilder::new()
                    .max_rect(bar.shrink2(egui::vec2(14.0, 0.0)))
                    .layout(egui::Layout::right_to_left(egui::Align::Center));
                ui.scope_builder(bar, |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    s.area.status_ui(ui, &ctx);
                });
                for t in s.requests.take_toasts() {
                    s.said.push(format!("{t:?}"));
                    s.toasts.push(t);
                }
                s.toasts.show(ui.ctx(), s.palette);
            },
            state,
        );
    open(&mut h);
    h
}

/// The rail's press.
fn open(h: &mut Harness<'static, State>) {
    let ctx = AreaCtx::new(theme::lucid_dark(), &h.state().requests, &h.state().engine);
    ctx.raise(ShellEvent::of(OpenShare));
    h.run_steps(5);
}

/// The window comes to the front again.
fn focus_window(h: &mut Harness<'static, State>) {
    h.event(egui::Event::WindowFocused(true));
    h.run_steps(3);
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
    assert!(has(&h, "Start sharing"));
    // The relay is folded away once it is set.
    assert!(!has(&h, "self-hosted relay"));
    click(&mut h, "Relay");
    assert!(has(&h, "self-hosted relay"));
    assert!(has(&h, "Relay ready: 192.168.1.5:8790"));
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
    assert_eq!(
        engine.sent("/api/collab/start"),
        [r#"{"allowEdit":false,"favModels":[]}"#]
    );
    assert!(said(&h, "Sharing started"));
    assert!(has(&h, "Live \u{b7} 192.168.1.5:8790"));
    assert!(has(&h, PHONE) && has(&h, DESKTOP));
    // The view-only invite is the view link, never the one that drives.
    assert!(!has(&h, DRIVE) && !has(&h, DESKTOP_DRIVE));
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
    assert!(said(&h, "Invite link + QR \u{b7} desktop link copied"));
}

#[test]
fn the_roster_follows_the_engine() {
    let engine = Fake::live();
    let mut h = harness(engine.clone());
    assert!(has(&h, "Priya") && has(&h, "view") && has(&h, "Connected participants: 1"));
    lock(&engine.0).guests.clear();
    next_poll(&mut h);
    assert!(has(&h, "Connected participants: 0"));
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
    click(&mut h, "Relay");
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
    focus_window(&mut h);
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
fn stop_stays_in_view_under_the_links_on_a_narrow_window() {
    let h = harness_at(Fake::live(), "lucid-dark", NARROW);
    let stop = h.get_by_label("Stop sharing").rect();
    assert!(h.state().docks[0].contains_rect(stop), "{stop:?}");
}

const DRIVE_BOX: &str = "Let a guest drive this session (edit) - their prompts run here, through your security gate. Otherwise guests are view-only.";

#[test]
fn an_edit_share_hands_out_both_links_each_under_its_own_name() {
    let engine = Fake::configured();
    let prefs = MemPrefs::default();
    lucid_ui::areas::UiPrefs::set(&prefs, "lucid.model-favs", r#"["a/one"]"#).expect("memory");
    let mut h = harness_with(
        engine.clone(),
        "lucid-dark",
        Vec2::new(1320.0, 1900.0),
        prefs,
    );
    click(&mut h, DRIVE_BOX);
    click(&mut h, "Start sharing");
    assert_eq!(
        engine.sent("/api/collab/start"),
        [r#"{"allowEdit":true,"favModels":["a/one"]}"#]
    );
    assert!(said(&h, "Sharing started (edit)"));
    assert!(has(&h, "can edit"));
    // Make the dock tall enough for both invites.
    let grip = h.state().docks[0].right_top() + egui::vec2(-160.0, 20.0);
    h.drag_at(grip);
    h.hover_at(grip - egui::vec2(0.0, 2000.0));
    h.run_steps(2);
    h.drop_at(grip - egui::vec2(0.0, 2000.0));
    h.run_steps(2);
    let edge = h.state().docks[0].center_bottom() - egui::vec2(0.0, 2.0);
    h.drag_at(edge);
    h.hover_at(edge + egui::vec2(0.0, 1500.0));
    h.run_steps(2);
    h.drop_at(edge + egui::vec2(0.0, 1500.0));
    h.run_steps(4);
    dismiss(&mut h);
    for (n, url, what) in [
        (0, DRIVE, "Edit invite link \u{b7} phone link copied"),
        (1, PHONE, "View-only invite link \u{b7} phone link copied"),
    ] {
        let mut copies: Vec<_> = h.query_all_by_label("Copy phone link").collect();
        copies.sort_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
        copies[n].click();
        drop(copies);
        h.step();
        let commands = &h.output().platform_output.commands;
        let holds = |t: &str| {
            let want =
                |c: &egui::OutputCommand| matches!(c, egui::OutputCommand::CopyText(x) if x == t);
            commands.iter().any(want)
        };
        assert!(holds(url), "{what}");
        h.run_steps(3);
        assert!(said(&h, what), "{what}: {:?}", h.state().said);
    }
}

#[test]
fn the_box_alone_gives_no_edit_link_when_the_engine_shares_view_only() {
    let engine = Fake::configured();
    lock(&engine.0).hold = Some("/api/collab/start");
    let mut h = harness(engine.clone());
    click(&mut h, DRIVE_BOX);
    click(&mut h, "Start sharing");
    let Held(reply, body) = lock(&engine.0).held.pop().expect("a held start");
    lock(&engine.0).edit = false;
    reply(Ok(
        body.replace(r#""allowEdit":true"#, r#""allowEdit":false"#)
    ));
    h.run_steps(4);
    assert!(has(&h, "Stop sharing"));
    assert!(!has(&h, DRIVE) && !has(&h, DESKTOP_DRIVE) && !has(&h, "can edit"));
    next_poll(&mut h);
    assert_eq!(engine.sent("/api/collab/guest-inbox"), Vec::<String>::new());
}

#[test]
fn an_unanswered_start_says_so_and_a_late_answer_still_counts() {
    let engine = Fake::configured();
    lock(&engine.0).hold = Some("/api/collab/start");
    let mut h = harness(engine.clone());
    click(&mut h, "Start sharing");
    let held = lock(&engine.0).held.pop().expect("a held start");
    lock(&engine.0).live = false;
    h.run_steps(610);
    assert!(said(
        &h,
        "The engine has not answered yet. The share may be live."
    ));
    let Held(reply, body) = held;
    lock(&engine.0).live = true;
    reply(Ok(body));
    h.run_steps(3);
    assert!(has(&h, "Stop sharing"));
}

#[test]
fn a_closed_dock_asks_the_engine_nothing_unless_guests_may_drive() {
    let engine = Fake::live();
    let mut h = harness(engine.clone());
    click(&mut h, "Close Session Share");
    assert_eq!(h.state().docks, []);
    let before = lock(&engine.0).calls.len();
    h.run_steps(200);
    assert_eq!(lock(&engine.0).calls.len(), before);

    lock(&engine.0).edit = true;
    open(&mut h);
    click(&mut h, "Close Session Share");
    let before = engine.sent("/api/collab/guest-inbox").len();
    h.run_steps(130);
    let read = engine.sent("/api/collab/guest-inbox").len() - before;
    assert!((2..=4).contains(&read), "{read} reads in 6.5 s");
}

#[test]
fn an_idle_dock_reads_once_and_again_when_the_window_comes_back() {
    let engine = Fake::configured();
    let mut h = harness(engine.clone());
    let before = engine.sent("/api/collab/status").len();
    h.run_steps(200);
    assert_eq!(engine.sent("/api/collab/status").len(), before);
    focus_window(&mut h);
    assert_eq!(engine.sent("/api/collab/status").len(), before + 1);
}

#[test]
fn the_dock_moves_snaps_resizes_and_keeps_its_shape() {
    let mut h = harness(Fake::configured());
    let first = h.state().docks[0];
    assert_eq!(first.size(), egui::vec2(372.0, 496.0));
    let drag = |h: &mut Harness<'static, State>, from: egui::Pos2, by: Vec2| {
        h.drag_at(from);
        h.run_steps(1);
        h.hover_at(from + by);
        h.run_steps(2);
        h.drop_at(from + by);
        h.run_steps(3);
    };
    let grip = |h: &Harness<'static, State>| h.state().docks[0].min + egui::vec2(120.0, 20.0);
    let from = grip(&h);
    drag(&mut h, from, egui::vec2(-300.0, -100.0));
    let moved = h.state().docks[0];
    assert!(
        (moved.left() - first.left() + 300.0).abs() < 8.0,
        "{moved:?}"
    );
    // Near the rail it comes to lie beside it.
    let from = grip(&h);
    drag(&mut h, from, egui::vec2(80.0 - moved.left(), 0.0));
    assert_eq!(h.state().docks[0].left(), 66.0);
    let corner = h.state().docks[0].max - egui::vec2(3.0, 3.0);
    drag(&mut h, corner, egui::vec2(100.0, -60.0));
    let shaped = h.state().docks[0];
    assert!((shaped.width() - 472.0).abs() < 8.0, "{shaped:?}");
    click(&mut h, "Sharing options");
    assert!(!has(&h, DRIVE_BOX));

    // The next run of the app: the same place, the same section folded.
    let prefs = MemPrefs::from_entries(h.state().prefs.entries());
    let again = harness_with(Fake::configured(), "lucid-dark", WIDE, prefs);
    assert_eq!(again.state().docks[0], shaped);
    assert!(!has(&again, DRIVE_BOX) && has(&again, "Sharing options"));
}

#[test]
fn the_pill_counts_the_guests_and_brings_the_dock_back() {
    let mut h = harness(Fake::live());
    click(&mut h, "Minimize Session Share");
    assert_eq!(h.state().docks, []);
    assert!(has(&h, "Restore Session Share"));
    // A pill of the last run never hides a dock that was asked for.
    let prefs = MemPrefs::from_entries(h.state().prefs.entries());
    assert_eq!(
        harness_with(Fake::live(), "lucid-dark", WIDE, prefs)
            .state()
            .docks
            .len(),
        1
    );
    click(&mut h, "Restore Session Share");
    assert_eq!(h.state().docks.len(), 1);
    assert!(!has(&h, "Restore Session Share"));
}

#[test]
fn esc_closes_the_dock_only_while_it_has_the_keys() {
    let mut h = harness(Fake::configured());
    // A press on the page takes the keys away.
    let page = egui::pos2(200.0, 200.0);
    h.drag_at(page);
    h.drop_at(page);
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert_eq!(h.state().docks.len(), 1);
    click(&mut h, "Connected participants: 0");
    assert!(has(&h, "No one connected yet"));
    // One Esc closes one thing: the list first.
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(!has(&h, "No one connected yet") && h.state().docks.len() == 1);
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert_eq!(h.state().docks, []);
}

#[test]
fn a_kept_relay_is_painted_at_once_but_starts_nothing_and_holds_no_address() {
    let engine = Fake::configured();
    let h = harness(engine);
    let kept = h.state().prefs.entries();
    let snapshot = &kept["lucid.shareDock.snapshot"];
    assert!(snapshot.contains("192.168.1.5:8790") && !snapshot.contains("wss://"));
    let slow = Fake::configured();
    lock(&slow.0).hold = Some("/api/collab/status");
    let prefs = MemPrefs::from_entries(kept);
    let mut h = harness_with(slow.clone(), "lucid-dark", WIDE, prefs);
    assert!(has(&h, "updating\u{2026}"));
    click(&mut h, "Start sharing");
    assert_eq!(slow.sent("/api/collab/start"), Vec::<String>::new());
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
            focus_window(&mut h);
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
            let report = audit_noted(&h);
            assert!(report.is_clean(), "{row} {theme_id} {tag}: {report:?}");
            // An open menu lies over the page by design: after the audit.
            if row == "COLLAB-117" {
                open_picker(&mut h);
            }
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
    });
}

#[test]
fn stills_of_a_running_relay() {
    stills("APPD-097", Fake::default, |h| {
        open_host(h);
        click(h, TOGGLE);
        dismiss(h);
    });
}

#[test]
fn stills_of_an_edit_share() {
    fn engine() -> Fake {
        let fake = Fake::live();
        {
            let mut w = lock(&fake.0);
            w.edit = true;
            w.guests = vec![("Priya", "edit"), ("sam@example.com", "view")];
        }
        fake
    }
    stills("COLLAB-078", engine, |h| {
        click(h, "Connected participants: 2");
    });
}

#[test]
fn stills_of_the_pill() {
    stills("COLLAB-047", Fake::live, |h| {
        click(h, "Minimize Session Share");
    });
}

#[test]
fn a_refused_relay_and_an_ended_share_say_why() {
    let why = "your organization allows only approved relays";
    let refused = || {
        Fake::with(|w| {
            w.relay = Some("wss://relay.example".into());
            w.refused = Some(r#""your organization allows only approved relays""#);
            w.ended = Some(r#""the relay was taken off the approved list""#);
        })
    };
    let mut h = harness_at(refused(), "lucid-dark", NARROW);
    assert!(has(&h, why));
    assert!(has(&h, "Enter a relay your organization approves."));
    assert!(h.query_all_by_label("Relay URL").next().is_some());
    assert!(h.query_by_label_contains("Sharing stopped: ").is_some());
    assert!(
        h.query_by_label_contains("No relay is configured yet")
            .is_none()
    );
    assert!(!has(&h, "Start sharing"));
    shot(&mut h, "share-refused-dark-after");
    shot(
        &mut harness_at(refused(), "lucid-light", NARROW),
        "share-refused-light-after",
    );
    let before = || Fake::with(|_| {});
    shot(
        &mut harness_at(before(), "lucid-dark", NARROW),
        "share-refused-dark-before",
    );
    shot(
        &mut harness_at(before(), "lucid-light", NARROW),
        "share-refused-light-before",
    );

    let h = harness(Fake::configured());
    assert!(h.query_by_label_contains("Sharing stopped").is_none());
    assert!(!has(&h, "Enter a relay your organization approves."));
    // A damaged reason fails the whole status: unknown, so no Start.
    let h = harness(Fake::with(|w| {
        w.relay = Some("wss://relay.example".into());
        w.refused = Some("true");
    }));
    assert!(!has(&h, "Start sharing"));
    assert!(
        h.query_by_label_contains("No relay is configured yet")
            .is_none()
    );
}

/// Saves the frame as `<dir>/<name>.png` when `LUCID_SHOTS` names a directory.
fn shot(h: &mut Harness<'static, State>, name: &str) {
    if let Ok(dir) = std::env::var("LUCID_SHOTS") {
        let png = h.render().expect("render");
        png.save(format!("{dir}/{name}.png")).expect("save");
    }
}

#[test]
fn the_guest_full_auto_switch_is_pressable_at_every_size() {
    let name = "Prompts from the edit link follow my full auto";
    for theme_id in ["lucid-dark", "lucid-light"] {
        for size in [
            NARROW,
            WIDE,
            Vec2::new(1920.0, 1080.0),
            Vec2::new(2560.0, 1440.0),
        ] {
            let at = format!("{theme_id} {}x{}", size.x, size.y);
            let engine = Fake::default();
            lock(&engine.0).relay = Some("wss://relay.example".to_owned());
            let mut h = harness_at(engine, theme_id, size);
            open(&mut h);
            assert!(h.query_by_label(name).is_none(), "{at}: view only");
            click(&mut h, DRIVE_BOX);
            h.get_by_label(name).scroll_to_me();
            h.run();
            let warning = "While this chat is in full auto, anyone with that link can run commands on this computer.";
            assert!(h.query_by_label(warning).is_some(), "{at}");
            let report = audit_noted(&h);
            assert!(report.is_clean(), "{at}: {report:?}");
            if let Ok(dir) = std::env::var("LUCID_SHOTS") {
                let png = h.render().expect("render");
                let shade = theme_id.trim_start_matches("lucid-");
                png.save(format!("{dir}/share-guest-auto-{shade}-{}.png", size.x))
                    .expect("save");
            }
            h.get_by_label(name).click();
            h.run();
            let on = h.get_by_label(name).accesskit_node().toggled();
            assert_eq!(on, Some(egui::accesskit::Toggled::False), "{at}");
        }
    }
}

fn press_at(h: &mut Harness<'static, State>, at: egui::Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    h.drag_at(at);
    h.run_steps(1);
    h.drop_at(at);
    h.run_steps(4);
}

/// Real wheel turns over the dock until the node reading `label` is above the dock's foot.
fn into_view(h: &mut Harness<'static, State>, label: &str) -> egui::Pos2 {
    for _ in 0..30 {
        let at = h.get_by_label(label).rect();
        let foot = h.get_by_label("Join someone else's session").rect().top();
        if at.bottom() < foot - 4.0 {
            return at.center();
        }
        let over = h.state().docks[0].center();
        h.hover_at(over);
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -80.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(8);
    }
    panic!("{label} never came into view");
}

/// Each note is inside the dock, on the dock's layer, and nothing overlaps.
fn notes_on_top(h: &Harness<'static, State>, notes: &[&str], at: &str) {
    let dock = h.state().docks[0];
    let title = h
        .get_by_role_and_label(egui::accesskit::Role::Heading, "Session Share")
        .rect()
        .center();
    for note in notes {
        let r = h.get_by_label(note).rect();
        assert!(dock.contains_rect(r), "{at}: {note} {r:?} in {dock:?}");
        assert_eq!(
            h.ctx.layer_id_at(r.center()),
            h.ctx.layer_id_at(title),
            "{at}: {note}"
        );
    }
    let report = audit_noted(h);
    assert!(report.is_clean(), "{at}: {report:?}");
}

/// The refusal and the ended notes where the dock first floats and snapped beside the rail: the
/// controls under them take real presses and keys, and Esc closes the dock.
#[test]
fn ux_share_notes_take_real_input() {
    const WHY: &str = "your organization allows only approved relays";
    const ENDED: &str = "Sharing stopped: the relay was taken off the approved list";
    const ENTER: &str = "Enter a relay your organization approves.";
    const NO_RELAY: &str = "Enter a self-hosted wss:// URL, or tick the public relay.";
    let sizes = [
        Vec2::new(940.0, 600.0),
        Vec2::new(1320.0, 860.0),
        Vec2::new(1920.0, 1080.0),
        Vec2::new(2560.0, 1440.0),
    ];
    let engine = |refused: bool| {
        Fake::with(|w| {
            w.relay = Some("wss://relay.example".into());
            w.ended = Some(r#""the relay was taken off the approved list""#);
            if refused {
                w.refused = Some(r#""your organization allows only approved relays""#);
            }
        })
    };
    for theme_id in ["lucid-dark", "lucid-light"] {
        for size in sizes {
            for snapped in [false, true] {
                let at = format!("{theme_id} {size:?} snapped {snapped}");
                let snap = |h: &mut Harness<'static, State>| {
                    if !snapped {
                        return;
                    }
                    let dock = h.state().docks[0];
                    let from = dock.min + egui::vec2(120.0, 20.0);
                    let to = from + egui::vec2(80.0 - dock.left(), 0.0);
                    h.drag_at(from);
                    h.run_steps(1);
                    h.hover_at(to);
                    h.run_steps(2);
                    h.drop_at(to);
                    h.run_steps(3);
                    assert_eq!(h.state().docks[0].left(), 66.0, "{at}");
                };

                let mut h = harness_at(engine(true), theme_id, size);
                snap(&mut h);
                notes_on_top(&h, &[ENDED, WHY, ENTER], &at);
                for name in ["Minimize Session Share", "Close Session Share"] {
                    h.get_by_label(name);
                }
                // A press with nothing chosen answers with the form's own words.
                let save = into_view(&mut h, "Save relay");
                press_at(&mut h, save);
                assert!(h.query_by_label(NO_RELAY).is_some(), "{at}");
                h.key_press(egui::Key::Escape);
                h.run_steps(3);
                assert_eq!(h.state().docks, [], "{at}");

                // A relay that may be used: the ended note stays and Start is still in reach.
                let e = engine(false);
                let mut h = harness_at(e.clone(), theme_id, size);
                snap(&mut h);
                notes_on_top(&h, &[ENDED], &at);
                let start = into_view(&mut h, "Start sharing");
                press_at(&mut h, start);
                assert_eq!(e.sent("/api/collab/start").len(), 1, "{at}");
            }
        }
    }
}

/// No note is made up while the answer is out, or when it cannot be read.
#[test]
fn ux_share_notes_are_quiet_while_the_status_is_unknown() {
    let slow = Fake::configured();
    lock(&slow.0).hold = Some("/api/collab/status");
    let broken = Fake::with(|w| w.broken = Some("/api/collab/status"));
    for (engine, says) in [(slow, "Loading\u{2026}"), (broken, "HTTP 500")] {
        let h = harness(engine);
        assert!(h.query_by_label_contains(says).is_some(), "{says}");
        assert!(h.query_by_label_contains("Sharing stopped").is_none());
        assert!(h.query_by_label_contains("approves").is_none());
        assert!(!has(&h, "Start sharing"));
    }
}

const FOLLOWS: &str = "Prompts from the edit link follow my full auto";
const WARNING: &str =
    "While this chat is in full auto, anyone with that link can run commands on this computer.";
const UNREAD: &str = "Could not read the full auto setting";

/// A share that a guest may drive starts under its warning. Watching needs none.
#[test]
fn a_driven_share_waits_for_the_full_auto_state_and_a_watched_one_does_not() {
    let starts = |e: &Fake| e.sent("/api/collab/start").len();
    let slow = Fake::configured();
    lock(&slow.0).hold = Some("/api/modes");
    let mut h = harness(slow.clone());
    click(&mut h, DRIVE_BOX);
    click(&mut h, "Start sharing");
    assert!(!has(&h, WARNING));
    assert_eq!(starts(&slow), 0, "the state is not known");
    let Held(reply, body) = lock(&slow.0).held.pop().expect("a held read");
    reply(Ok(body));
    h.run_steps(3);
    assert!(has(&h, WARNING) && has(&h, FOLLOWS));
    // A change on its way is not the engine's word yet.
    lock(&slow.0).hold = Some("/api/collab/guest-auto");
    click(&mut h, FOLLOWS);
    click(&mut h, "Start sharing");
    assert_eq!(starts(&slow), 0, "the change is not known to have landed");
    let Held(reply, body) = lock(&slow.0).held.pop().expect("a held change");
    reply(Ok(body));
    h.run_steps(3);
    click(&mut h, "Start sharing");
    assert_eq!(starts(&slow), 1);

    let watched = Fake::with(|w| {
        w.relay = Some("wss://192.168.1.5:8790".to_owned());
        w.broken = Some("/api/modes");
    });
    let mut h = harness(watched.clone());
    click(&mut h, "Start sharing");
    assert_eq!(starts(&watched), 1, "view only");
}

#[test]
fn a_full_auto_state_that_does_not_come_is_said_and_asked_for_again() {
    for silent in [false, true] {
        let engine = Fake::configured();
        if silent {
            lock(&engine.0).hold = Some("/api/modes");
        } else {
            lock(&engine.0).broken = Some("/api/modes");
        }
        let mut h = harness(engine.clone());
        click(&mut h, DRIVE_BOX);
        // Ten seconds and a bit.
        h.run_steps(if silent { 210 } else { 3 });
        assert!(has(&h, UNREAD), "silent {silent}");
        click(&mut h, "Start sharing");
        assert_eq!(engine.sent("/api/collab/start").len(), 0);
        shot(&mut h, "share-guest-unread");
        lock(&engine.0).broken = None;
        click(&mut h, "Retry");
        assert!(has(&h, WARNING), "silent {silent}");
        shot(&mut h, "share-guest-read");
        click(&mut h, "Start sharing");
        assert_eq!(engine.sent("/api/collab/start").len(), 1);
    }
}

/// In full auto, what guests get is said where the box is ticked, above Start, in view as the dock
/// opens, and nothing claims that their prompts wait for an approval.
#[test]
fn the_guest_switch_and_its_warning_are_in_view_above_start() {
    for size in [egui::vec2(940.0, 600.0), egui::vec2(1320.0, 860.0)] {
        let engine = Fake::with(|w| {
            w.relay = Some("wss://192.168.1.5:8790".to_owned());
            w.full_auto = true;
        });
        let mut h = harness_at(engine, "lucid-dark", size);
        h.get_by_label_contains("Let a guest drive").click();
        h.run_steps(5);
        let approvals =
            |h: &Harness<'static, State>| h.query_all_by_label_contains("your approvals").count();
        assert_eq!(approvals(&h), 0, "{size:?}");
        let dock = h.state().docks[0];
        let start = h.get_by_label("Start sharing").rect();
        for part in [
            "Prompts from the edit link follow my full auto",
            "While this chat is in full auto, anyone with that link can run commands on this computer.",
        ] {
            let r = h.get_by_label(part).rect();
            assert!(
                r.bottom() <= start.top(),
                "{size:?} {part}: {r:?} {start:?}"
            );
        }
        assert!(
            start.bottom() <= dock.bottom() - 43.0,
            "{size:?} {start:?} {dock:?}"
        );
        click(&mut h, "Start sharing");
        assert!(!said(&h, "approvals"), "{size:?} toast");
        assert_eq!(approvals(&h), 0, "{size:?} live");
    }
}
