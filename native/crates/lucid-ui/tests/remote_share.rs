// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Hosting a view-only Session Share (`desktop/renderer/app.ts` `openSharePanel`), driven through
//! the `remote` area against a fake engine (COLLAB-052..055, 072, 073, 075..078).

use std::sync::{Arc, Mutex, PoisonError};

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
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

/// What the fake engine holds.
#[derive(Debug, Default)]
struct World {
    /// The engine is not running.
    down: bool,
    /// The configured relay URL.
    relay: Option<String>,
    gated: bool,
    live: bool,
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
    fn relay_json(&self) -> String {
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
        format!(
            r#"{{"active":true,"roomId":"room1","viewLink":"{DESKTOP}","browserLink":"{DRIVE}","browserViewLink":"{PHONE}","relayLabel":"192.168.1.5:8790","relaySource":"self-hosted","allowEdit":false,"participantCount":{},"participants":[{}]{relay}}}"#,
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

/// After stills in both themes and both widths, with the layout audit.
fn stills(row: &str, engine: fn() -> Fake) {
    let mut results = SnapshotResults::new();
    for theme_id in ["lucid-dark", "lucid-light"] {
        for (size, tag) in [(WIDE, "wide"), (NARROW, "narrow")] {
            let mut h = harness_at(engine(), theme_id, size);
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{row} {theme_id} {tag}: {report:?}");
            let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
            h.snapshot_options(
                format!("COLLAB-{row}-after-{theme_id}-{tag}"),
                &SnapshotOptions::new().output_path(out),
            );
            results.extend(h.take_snapshot_results());
        }
    }
}

#[test]
fn stills_of_relay_setup() {
    stills("073", Fake::default);
}

#[test]
fn stills_of_a_ready_share() {
    stills("077", Fake::configured);
}

#[test]
fn stills_of_a_live_share() {
    stills("076", Fake::live);
}
