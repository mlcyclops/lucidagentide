// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/net_monitor.ts` (P-NETSTAT.1, ADR-0423): the status-bar network
//! segment, its popover, the held-toast list and the stand-by card that replaces a reply which
//! died on the network. The host calls [`NetMonitor::poll`] every frame; it lands a finished
//! probe and starts the next one when due. Every verdict is a call into [`super::net_status`].

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Color32, RichText, Sense, Ui, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::thread::boxed;
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::type_scale::{BODY, ROW, SMALL};
use lucid_ui_kit::widgets::{ToastOpts, button, one_line_label};

use super::net_status::{
    FailureCause, NetState, NetTone, NetView, OsNet, RECENT, Readiness, StandbyInput,
    effective_state, fmt_latency, net_label, readiness_pending, should_hold_toast, standby_verdict,
};
use super::perf_tier::Visibility;
use super::{Tone, data, js_num, js_round};
use crate::areas::{AreaCtx, EngineCall, NetSnapshot};

/// Poll period while anything is unsettled (ms).
pub const FAST_POLL_MS: f64 = 3_000.0;
/// Poll period once stable (ms).
pub const STEADY_POLL_MS: f64 = 20_000.0;
/// Poll period while hidden (ms).
pub const HIDDEN_POLL_MS: f64 = 60_000.0;
/// Held notices kept.
pub const MAX_HELD: usize = 20;
/// The boot line gives way after this long on a stable link (ms).
pub const BOOT_STANDBY_MAX_MS: f64 = 120_000.0;

/// A boot dependency the segment waits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReadyKey {
    /// The live model list.
    Models,
    /// Settings.
    Settings,
}

/// Whether a boot dependency landed or was lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Landed {
    /// It landed.
    Yes,
    /// It was lost.
    No,
}

/// Whether a probe waits for its cadence or goes now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Probe {
    /// Only when due.
    WhenDue,
    /// Now ("Check now", an OS online/offline flip, the window showing).
    Now,
}

/// A notice held while the link was down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldNotice {
    /// Title.
    pub title: String,
    /// Body.
    pub desc: String,
}

/// What a popover click asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum NetPopAction {
    /// "Check now".
    CheckNow,
    /// "Clear held notices".
    ClearHeld,
}

type Slot = Arc<Mutex<Option<Option<NetView>>>>;

/// The monitor's state (`net_monitor.ts` module state).
#[derive(Debug)]
pub struct NetMonitor {
    view: Option<NetView>,
    /// engine, models and settings (network is derived when read).
    have: Readiness,
    booted: bool,
    boot_at: f64,
    held: Vec<HeldNotice>,
    /// The popover is open.
    pub open: bool,
    inflight: Option<Slot>,
    next_at: f64,
}

impl NetMonitor {
    /// A monitor started at `now` (ms).
    pub fn new(now: f64) -> Self {
        Self {
            view: None,
            have: Readiness::default(),
            booted: false,
            boot_at: now,
            held: Vec::new(),
            open: false,
            inflight: None,
            next_at: now,
        }
    }

    /// The view the cards and classifier read: withheld while the engine is not answering.
    pub fn view(&self) -> Option<&NetView> {
        self.view.as_ref().filter(|_| self.have.engine)
    }

    /// Readiness right now.
    pub fn readiness(&self, os: OsNet) -> Readiness {
        Readiness {
            engine: self.have.engine,
            network: os.up() && self.view.as_ref().is_some_and(|v| v.stable),
            models: self.have.models,
            settings: self.have.settings,
        }
    }

    /// Still in the boot standby.
    pub fn booting(&self) -> bool {
        !self.booted
    }

    /// Held notices, newest first.
    pub fn held(&self) -> &[HeldNotice] {
        &self.held
    }

    fn changed(&mut self, os: OsNet, now: f64) {
        if !self.booted {
            let r = self.readiness(os);
            if readiness_pending(r).is_none()
                || (r.engine && r.network && now - self.boot_at > BOOT_STANDBY_MAX_MS)
            {
                self.booted = true;
            }
        }
    }

    /// A boot dependency landed or was lost.
    pub fn set_ready(&mut self, key: ReadyKey, on: Landed, os: OsNet, now: f64) {
        let on = on == Landed::Yes;
        match key {
            ReadyKey::Models => self.have.models = on,
            ReadyKey::Settings => self.have.settings = on,
        }
        self.changed(os, now);
    }

    /// Lands a probe reply: `Some(view)` when the engine answered.
    pub fn apply(&mut self, view: Option<NetView>, os: OsNet, now: f64) {
        match view {
            Some(v) => {
                self.view = Some(v);
                self.have.engine = true;
            }
            None => self.have.engine = false,
        }
        self.changed(os, now);
    }

    /// The next poll delay: 3 s unsettled, 20 s stable, 60 s hidden.
    pub fn poll_delay(&self, vis: Visibility, os: OsNet) -> f64 {
        let settled = self.booted
            && effective_state(self.view.as_ref(), os) == NetState::Online
            && self.view.as_ref().is_some_and(|v| v.stable);
        if vis == Visibility::Hidden {
            HIDDEN_POLL_MS
        } else if settled {
            STEADY_POLL_MS
        } else {
            FAST_POLL_MS
        }
    }

    /// Probes now (`GET /api/net-status?model=`), lands a finished reply, and re-arms the cadence.
    /// Call every frame with [`Probe::WhenDue`]; [`Probe::Now`] skips the wait.
    pub fn poll(
        &mut self,
        ctx: &AreaCtx<'_>,
        model: &str,
        now: f64,
        vis: Visibility,
        os: OsNet,
        probe: Probe,
    ) {
        if let Some(slot) = &self.inflight {
            let got = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(v) = got {
                self.inflight = None;
                self.apply(v, os, now);
                self.next_at = now + self.poll_delay(vis, os);
            }
        }
        if self.inflight.is_some() || (probe == Probe::WhenDue && now < self.next_at) {
            return;
        }
        let slot: Slot = Arc::default();
        let sink = Arc::clone(&slot);
        self.inflight = Some(slot);
        ctx.engine().call(
            EngineCall::get(format!("/api/net-status?model={}", encode(model))),
            Box::new(move |r| {
                let v = r
                    .ok()
                    .and_then(|b| serde_json::from_str::<serde_json::Value>(&b).ok())
                    .and_then(|v| NetView::from_json(data(&v)));
                *sink.lock().unwrap_or_else(PoisonError::into_inner) = Some(v);
            }),
        );
    }

    /// How long until the next probe goes out; a probe in flight wakes the window itself.
    pub(crate) fn next_in(&self, now: f64) -> std::time::Duration {
        let ms = if self.inflight.is_some() {
            HIDDEN_POLL_MS
        } else {
            (self.next_at - now).max(0.0)
        };
        std::time::Duration::from_secs_f64(ms / 1000.0)
    }

    /// Offers a toast to the hold: `true` when it was held (do not show it).
    pub fn hold_toast(&mut self, t: &ToastOpts, os: OsNet) -> bool {
        let tone = match t.tone {
            lucid_ui_kit::widgets::ToastTone::Warn => "warn",
            lucid_ui_kit::widgets::ToastTone::Danger => "danger",
            _ => "info",
        };
        if !should_hold_toast(tone, &t.title, &t.desc, self.view.as_ref(), os) {
            return false;
        }
        self.held.insert(
            0,
            HeldNotice {
                title: t.title.clone(),
                desc: t.desc.clone(),
            },
        );
        self.held.truncate(MAX_HELD);
        true
    }

    /// Empties the held list.
    pub fn clear_held(&mut self) {
        self.held.clear();
    }

    /// The segment's text, tone and tip (`paintSeg`).
    pub fn segment_text(&self, os: OsNet) -> (String, NetTone, String) {
        let lab = net_label(self.view(), os);
        let pending = if self.booted {
            None
        } else {
            readiness_pending(self.readiness(os))
        };
        let tone = if pending.is_some() && lab.tone == NetTone::Ok {
            NetTone::Idle
        } else {
            lab.tone
        };
        let text =
            pending.map_or_else(|| lab.text.clone(), |p| format!("{p}\u{2026} {}", lab.text));
        let tip = format!(
            "{}|{}{} Click for latency details.",
            lab.title,
            pending.map(|p| format!("{p}. ")).unwrap_or_default(),
            lab.detail
        );
        (text, tone, tip)
    }

    /// The status-bar segment: dot, text, held count. Click, Enter or Space toggles the popover.
    pub fn segment_ui(&mut self, ui: &mut Ui, p: &Palette, os: OsNet) -> egui::Response {
        let (text, tone, tip) = self.segment_text(os);
        let title = net_label(self.view(), os).title;
        let held = self.held.len();
        let resp = ui
            .scope_builder(egui::UiBuilder::new().sense(Sense::click()), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    dot(ui, tone_color(tone, p, ui));
                    // `.net-seg[data-tone]`.
                    let ink = match tone {
                        NetTone::Bad => p.color("red-txt"),
                        NetTone::Warn => p.color("amber-txt"),
                        _ => ui.visuals().override_text_color,
                    };
                    let ink = ink.unwrap_or_else(|| ui.visuals().text_color());
                    ui.add(
                        egui::Label::new(RichText::new(text.as_str()).color(ink))
                            .truncate()
                            .selectable(false)
                            .sense(Sense::hover()),
                    );
                    if held > 0 {
                        ui.label(RichText::new(held.to_string()).small().strong());
                    }
                });
            })
            .response;
        let name = format!("{title}. {text}");
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
        let resp = lucid_ui_kit::widgets::tooltip(resp, &tip);
        let keyed = resp.has_focus()
            && ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space));
        if resp.clicked() || keyed {
            self.open = !self.open;
        }
        resp
    }

    /// The popover body (`paintPop`); the host places it under the segment.
    pub fn popover_ui(&mut self, ui: &mut Ui, p: &Palette, os: OsNet) -> Option<NetPopAction> {
        let lab = net_label(self.view(), os);
        let r = self.readiness(os);
        ui.horizontal(|ui| {
            dot(ui, tone_color(lab.tone, p, ui));
            ui.label(RichText::new(lab.title.as_str()).strong());
        });
        ui.label(lab.detail.as_str());
        if let Some(v) = self.view.as_ref().filter(|v| !v.history.is_empty()) {
            sparkline(ui, p, &v.history);
        }
        let v = self.view.as_ref();
        let rows = [
            (
                "Provider host",
                v.map(|v| v.target.clone())
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| "not measured yet".to_owned()),
            ),
            ("Last round trip", fmt_latency(v.and_then(|v| v.last_ms))),
            ("Median", fmt_latency(v.and_then(|v| v.median_ms))),
            ("Jitter", fmt_latency(v.and_then(|v| v.jitter_ms))),
            (
                "Failed checks",
                v.map_or_else(
                    || "--".to_owned(),
                    |v| {
                        format!(
                            "{}% of the last {}",
                            js_num(js_round(v.loss * 100.0)),
                            js_num(v.samples.min(super::net_status::count_f(RECENT)))
                        )
                    },
                ),
            ),
            (
                "This computer",
                if os.up() {
                    "reports a network connection"
                } else {
                    "reports no network connection"
                }
                .to_owned(),
            ),
        ];
        egui::Grid::new("net-pop")
            .num_columns(2)
            .spacing([12.0, 4.0])
            .show(ui, |ui| {
                for (k, val) in rows {
                    ui.label(RichText::new(k).weak());
                    one_line_label(ui, &val);
                    ui.end_row();
                }
            });
        checklist(ui, p, r);
        if !self.held.is_empty() {
            ui.label(
                RichText::new(format!(
                    "Held while the connection was down ({})",
                    self.held.len()
                ))
                .strong(),
            );
            for h in &self.held {
                one_line_label(ui, &h.title);
                ui.label(RichText::new(h.desc.as_str()).weak());
            }
        }
        let mut out = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if button(ui, "Check now").clicked() {
                out = Some(NetPopAction::CheckNow);
            }
            if !self.held.is_empty() && button(ui, "Clear held notices").clicked() {
                out = Some(NetPopAction::ClearHeld);
            }
        });
        if out == Some(NetPopAction::ClearHeld) {
            self.clear_held();
        }
        out
    }
}

/// The popover's "Getting ready" checklist.
fn checklist(ui: &mut Ui, p: &Palette, r: Readiness) {
    ui.label(RichText::new("Getting ready").strong());
    for (label, ok) in [
        ("LUCID engine", r.engine),
        ("Stable network", r.network),
        ("Models", r.models),
        ("Settings", r.settings),
    ] {
        ui.horizontal(|ui| {
            // A filled green dot when ready, a hollow one while waiting (the font has no check glyph).
            let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
            if ok {
                ui.painter()
                    .circle_filled(r.center(), 4.0, Tone::Good.color(p, ui));
            } else {
                ui.painter()
                    .circle_stroke(r.center(), 4.0, (1.0, ui.visuals().weak_text_color()));
            }
            one_line_label(ui, label);
        });
    }
}

/// `encodeURIComponent`, for a query value.
pub(in crate::areas::settings) fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = std::fmt::Write::write_fmt(&mut out, format_args!("%{b:02X}"));
        }
    }
    out
}

fn tone_color(t: NetTone, p: &Palette, ui: &Ui) -> Color32 {
    match t {
        NetTone::Ok => Tone::Good,
        NetTone::Warn => Tone::Warn,
        NetTone::Bad => Tone::Bad,
        // `.net-dot { background: var(--txt-4) }`.
        NetTone::Idle => return p.color("txt-4").unwrap_or(Color32::GRAY),
    }
    .color(p, ui)
}

fn dot(ui: &mut Ui, c: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
    ui.painter().circle_filled(r.center(), 4.0, c);
}

/// The round-trip sparkline: failed probes are full-height red bars.
fn sparkline(ui: &mut Ui, p: &Palette, hist: &[Option<f64>]) {
    let peak = hist.iter().flatten().fold(400.0_f64, |a, b| a.max(*b));
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width().min(220.0), 28.0), Sense::hover());
    let w = rect.width() / f32::from(u16::try_from(hist.len().max(1)).unwrap_or(u16::MAX));
    let ok = Tone::Good.color(p, ui);
    let bad = Tone::Bad.color(p, ui);
    let mut x = rect.left();
    for h in hist {
        let (frac, c) = match h {
            None => (1.0_f32, bad),
            Some(ms) => (lossy_f32((ms / peak).max(0.08)), ok),
        };
        let top = rect.bottom() - rect.height() * frac;
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(x + 1.0, top),
                egui::pos2(x + w - 1.0, rect.bottom()),
            ),
            1.0,
            c,
        );
        x += w;
    }
}

/// A 0..1 ratio as f32 (display only).
fn lossy_f32(x: f64) -> f32 {
    // No lossless f64 to f32 conversion exists; three decimals are plenty for a bar height.
    format!("{:.3}", x.clamp(0.0, 1.0)).parse().unwrap_or(1.0)
}

/// What the stand-by card asks the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum StandbyEvent {
    /// Resend the held prompt now (auto or "Send now"). If the host could, it calls [`StandbyCard::sent`].
    Resend,
    /// The automatic budget is spent: show the switch-model card.
    GiveUp,
}

/// Where the card stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum StandbyPhase {
    /// Waiting.
    Waiting,
    /// "Sent again."
    Sent,
    /// The user stopped waiting.
    Stopped,
    /// Handed to the switch-model card.
    GaveUp,
}

/// The stand-by card (`renderNetStandby`).
#[derive(Debug, Clone)]
pub struct StandbyCard {
    /// Why it was held (network or starting).
    pub cause: FailureCause,
    /// The raw failure, shown small.
    pub reason: Option<String>,
    /// Automatic resends already spent.
    pub attempts: u32,
    /// The send itself was held while offline (see [`StandbyCard::offline_hold`]).
    pub held: bool,
    started_at: f64,
    phase: StandbyPhase,
    /// What the last verdict waits for.
    line: String,
}

impl StandbyCard {
    /// A card started at `now`.
    pub fn new(cause: FailureCause, reason: Option<String>, attempts: u32, now: f64) -> Self {
        Self {
            cause,
            reason,
            attempts,
            held: false,
            started_at: now,
            phase: StandbyPhase::Waiting,
            line: String::new(),
        }
    }

    /// Marks the card as an offline send hold: the prompt was never sent.
    #[must_use]
    pub fn offline_hold(mut self) -> Self {
        self.held = true;
        self
    }

    /// The phase.
    pub fn phase(&self) -> StandbyPhase {
        self.phase
    }

    /// The prompt goes out some other way: a waiting card sends nothing any more.
    pub fn stop(&mut self) {
        if self.phase == StandbyPhase::Waiting {
            self.phase = StandbyPhase::Stopped;
        }
    }

    /// The host resent the prompt.
    pub fn sent(&mut self) {
        self.phase = StandbyPhase::Sent;
    }

    /// The card's title.
    pub fn title(&self) -> &'static str {
        if self.cause == FailureCause::Starting {
            "LUCID is still starting up"
        } else {
            "Waiting for a stable connection"
        }
    }

    /// The explanation paragraph.
    pub fn body(&self) -> &'static str {
        let appc = self
            .reason
            .as_deref()
            .is_some_and(|r| r.to_lowercase().contains("appcontainer"));
        if self.held {
            "You are offline, so your message has not been sent yet. It is kept here and goes out as soon as the connection is stable."
        } else if self.cause == FailureCause::Starting && appc {
            "The agent engine was starting inside the Windows sandbox and did not answer in time. This is not a problem with your model. Your message is kept and will be sent again when everything has loaded."
        } else if self.cause == FailureCause::Starting {
            "The agent engine did not finish loading in time. This is common right after an update or on a slow connection, and it is not a problem with your model. Your message is kept and will be sent again when everything has loaded."
        } else {
            "Your message did not reach the model provider because the network dropped or is unstable. This is not a problem with your model. Your message is kept and will be sent again when the connection is stable."
        }
    }

    /// Runs the verdict while the card waits; drawn or not. `now` is in ms.
    pub fn tick(&mut self, net: &NetSnapshot, os: OsNet, now: f64) -> Option<StandbyEvent> {
        if self.phase != StandbyPhase::Waiting {
            return None;
        }
        let v = standby_verdict(&StandbyInput {
            cause: self.cause,
            view: net.view.as_ref(),
            os,
            models_ready: net.models_ready,
            waited_ms: now - self.started_at,
            attempts: self.attempts,
        });
        self.line = format!(
            "{}\u{2026} (waiting {}s)",
            v.line,
            js_num(js_round((now - self.started_at) / 1000.0))
        );
        if v.give_up {
            self.phase = StandbyPhase::GaveUp;
            return Some(StandbyEvent::GiveUp);
        }
        v.resend.then_some(StandbyEvent::Resend)
    }

    /// Draws the card; `Some` when "Send now" was pressed.
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        view: Option<&NetView>,
        os: OsNet,
    ) -> Option<StandbyEvent> {
        let lab = net_label(view, os);
        let st = effective_state(view, os);
        let mut ev = None;
        let line = match self.phase {
            StandbyPhase::Waiting => {
                ui.request_repaint_after(std::time::Duration::from_secs(1));
                self.line.clone()
            }
            StandbyPhase::Sent => "Sent again.".to_owned(),
            StandbyPhase::Stopped => "Stopped waiting. Nothing more will be sent; your message is above if you want to send it yourself.".to_owned(),
            StandbyPhase::GaveUp => String::new(),
        };
        let l = look(ui.ctx());
        boxed(ui, &l.no_response, Some(l.accent), |ui| {
            ui.set_min_width(ui.available_width());
            BODY.weight(600.0).label(ui, self.title(), l.txt);
            ui.add_space(8.0);
            ROW.line(1.5).label(ui, self.body(), l.txt_2);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                dot(ui, tone_color(lab.tone, p, ui));
                let readout = if matches!(st, NetState::Offline | NetState::Checking) {
                    lab.title.clone()
                } else {
                    format!(
                        "{} \u{b7} {}",
                        lab.title,
                        fmt_latency(view.and_then(|v| v.median_ms.or(v.last_ms)))
                    )
                };
                SMALL.label(ui, &readout, l.txt_2);
            });
            if !line.is_empty() {
                ui.add_space(8.0);
                ROW.label(ui, &line, l.txt_2);
            }
            if let Some(r) = &self.reason {
                ui.add_space(8.0);
                SMALL.line(1.5).label(ui, &format!("Details: {r}"), l.txt_3);
            }
            if self.phase == StandbyPhase::Waiting {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if button(ui, "Send now").clicked() {
                        ev = Some(StandbyEvent::Resend);
                    }
                    if button(ui, "Stop waiting").clicked() {
                        self.phase = StandbyPhase::Stopped;
                    }
                });
            }
        });
        ev
    }
}
