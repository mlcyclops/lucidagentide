// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! CUI lockdown as the session sees it (`app.ts` `showDodBanner`, `loadSessionMode`,
//! `renderSessionMode`, `applySessionMode`, `confirmSwitchToSearch`).
//!
//! The toggle shows once `/api/asksage` or `/api/managed` says lockdown is on, the banner once
//! `/api/session-mode` says the session is in CUI mode, and a mode change shows the engine's
//! answer. A read that fails is repeated, and until it is answered the title bar or the banner says
//! that the state is unknown.

use egui::{
    Color32, Context, CursorIcon, Frame, Id, Panel, Rect, Role, Sense, Stroke, StrokeKind, Ui,
    WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::paint::{Fill, Gradient, fill_rect, paint_icon};
use lucid_ui_kit::parts::{Button, ButtonKind, Dialog, Settling, Tone, badge_icon, settling};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::type_scale::{PANEL_TITLE, TypeStyle};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::{Value, json};

use super::{ANSWER_WITHIN, Inbox, Repeat, keep_all, place, send, take, wake_at};
use crate::areas::{AreaCtx, EngineCall};

/// egui data key: one of this area's dialogs is up.
pub(super) const MODAL_FLAG: &str = "lucid-onboarding-modal";
/// The dialogs of this area. One of them on top is not something that covered the window.
const OWN_DIALOGS: [&str; 7] = [
    "lucid-role-gate",
    "lucid-email-gate",
    "lucid-gov-gate",
    "lucid-gov-setup",
    "lucid-provider-choice",
    "lucid-search-confirm",
    "lucid-dod",
];
/// egui data key: the [`Strip`] over the conversation.
const BANNER_FLAG: &str = "lucid-cui-banner";

/// The consent banner's title (DTM-08-060).
pub const DOD_TITLE: &str = "Standard Mandatory DoD Notice and Consent";
/// The consent banner's opening paragraph.
pub const DOD_INTRO: &str = "You are accessing a U.S. Government (USG) Information System (IS) that is provided for USG-authorized use only. By using this IS (which includes any device attached to this IS), you consent to the following conditions:";
/// The consent banner's conditions.
pub const DOD_ITEMS: [&str; 5] = [
    "The USG routinely intercepts and monitors communications on this IS for purposes including, but not limited to, penetration testing, COMSEC monitoring, network operations and defense, personnel misconduct (PM), law enforcement (LE), and counterintelligence (CI) investigations.",
    "At any time, the USG may inspect and seize data stored on this IS.",
    "Communications using, or data stored on, this IS are not private, are subject to routine monitoring, interception, and search, and may be disclosed or used for any USG-authorized purpose.",
    "This IS includes security measures (e.g., authentication and access controls) to protect USG interests - not for your personal benefit or privacy.",
    "Notwithstanding the above, using this IS does not constitute consent to PM, LE or CI investigative searching or monitoring of the content of privileged communications, or work product, related to personal representation or services by attorneys, psychotherapists, or clergy, and their assistants. Such communications and work product are private and confidential. See User Agreement for details.",
];

/// The height of the consent dialog besides the notice: margins, title, lines and the button.
const DOD_REST: f32 = 180.0;
const MODE_TIP: &str = "CUI vs Search mode|In CUI mode there is NO web search (spillage risk). To search the web, open another chat session and switch it to Search - never run search in a CUI thread.";
const BANNER_TIP: &str = "CUI session|Controlled Unclassified Information handling. Web search is disabled to prevent spillage. To search the web, open another chat session and switch it to Search mode.";

const UNKNOWN_TIP: &str = "Lockdown state unknown|The engine has not said whether CUI lockdown is on. LUCID keeps asking. Until it answers, treat this session as a CUI session.";
const MODE_UNKNOWN_TIP: &str = "Session mode unknown|CUI lockdown is on, and the engine has not said whether web search is on for this session. LUCID keeps asking. Until it answers, treat this session as a CUI session.";

/// A session's web search mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the two modes of /api/session-mode"
)]
pub enum Mode {
    /// No web search.
    Cui,
    /// Web search on.
    Search,
}

impl Mode {
    fn wire(self) -> &'static str {
        match self {
            Self::Cui => "cui",
            Self::Search => "search",
        }
    }

    fn of(data: &Value) -> Option<Self> {
        match data.get("mode").and_then(Value::as_str) {
            Some("cui") => Some(Self::Cui),
            Some("search") => Some(Self::Search),
            _ => None,
        }
    }
}

/// What the strip over the conversation says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Strip {
    Cui,
    /// Lockdown is on, and the engine has not said which mode the session is in.
    ModeUnknown,
    /// The engine has not said whether lockdown is on.
    LockUnknown,
}

/// One lockdown source: what the engine said last.
#[derive(Debug, Default)]
struct Lock {
    /// `None` until answered, and again when a read fails while it was off.
    on: Option<bool>,
    /// Answers to reads before this number are older than what is known.
    from: u64,
}

impl Lock {
    #[expect(clippy::fn_params_excessive_bools, reason = "the engine's own flag")]
    fn land(&mut self, n: u64, on: bool) {
        if n >= self.from {
            self.on = Some(on);
            self.from = n + 1;
        }
    }

    /// The newest read failed. Lockdown that was on stays on until the engine says otherwise.
    fn miss(&mut self) {
        if self.on != Some(true) {
            self.on = None;
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Tag {
    /// `/api/asksage`, numbered so an older answer is dropped.
    Gov(u64),
    Managed(u64),
    Mode(u64),
    /// A mode change the user asked for.
    Set(u64, Mode),
}

/// Lockdown, the session mode and their dialogs.
#[derive(Debug, Default)]
pub(super) struct CuiSession {
    inbox: Inbox<Tag>,
    policy: Repeat,
    /// `/api/asksage` `only`.
    user_lock: Lock,
    /// `/api/managed` `asksageOnly`.
    managed_lock: Lock,
    /// Reads and changes of the mode share these numbers.
    mode_calls: Repeat,
    mode: Option<Mode>,
    /// The session [`Self::mode`] was read for; empty until the engine named one.
    session: String,
    /// Answers to calls before this number say nothing about the mode now.
    mode_from: u64,
    /// The mode has to be read as soon as no change is out.
    stale_mode: bool,
    /// The mode changes that are out, and when each is given up.
    changes: Vec<(u64, f64)>,
    /// Something covered the window last frame: Settings may have changed the lockdown.
    covered: bool,
    consent: Consent,
    confirm_search: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Consent {
    /// Lockdown not seen yet.
    #[default]
    NotDue,
    Showing,
    Agreed,
}

impl CuiSession {
    fn locked(&self) -> bool {
        self.user_lock.on == Some(true) || self.managed_lock.on == Some(true)
    }

    /// The engine said for both sources that lockdown is off.
    fn unlocked(&self) -> bool {
        self.user_lock.on == Some(false) && self.managed_lock.on == Some(false)
    }

    /// Nobody could say yet whether lockdown is on, and that takes longer than a normal answer.
    fn lock_unknown(&self, now: f64) -> bool {
        !self.locked() && !self.unlocked() && self.policy.in_doubt(now)
    }

    pub(super) fn session_changed(&mut self) {
        self.mode = None;
        self.session.clear();
        self.mode_from = self.mode_calls.latest + 1;
        self.mode_calls.answered();
        self.stale_mode = true;
        // The question was about the session before.
        self.confirm_search = false;
    }

    /// The engine answered the first-run setup: lockdown is on. A read follows, since that answer can
    /// come late.
    pub(super) fn lockdown_turned_on(&mut self) {
        self.user_lock = Lock {
            on: Some(true),
            from: self.policy.latest + 1,
        };
        self.policy.at = Some(0.0);
    }

    pub(super) fn modal_open(&self) -> bool {
        self.consent == Consent::Showing || self.confirm_search
    }

    fn read_policy(&mut self, ctx: &AreaCtx<'_>, now: f64) {
        let n = self.policy.start(now);
        let get = EngineCall::get;
        send(
            ctx,
            &self.inbox,
            Tag::Gov(n),
            get("/api/asksage"),
            |d| json!({ "only": d.get("only") }),
        );
        send(
            ctx,
            &self.inbox,
            Tag::Managed(n),
            get("/api/managed"),
            |d| json!({ "asksageOnly": d.get("asksageOnly") }),
        );
        self.stale_mode = true;
    }

    fn read_mode(&mut self, ctx: &AreaCtx<'_>, now: f64) {
        self.stale_mode = false;
        let n = self.mode_calls.start(now);
        let call = EngineCall::get("/api/session-mode");
        send(ctx, &self.inbox, Tag::Mode(n), call, keep_all);
    }

    fn set_mode(&mut self, ctx: &AreaCtx<'_>, now: f64, mode: Mode) {
        let n = self.mode_calls.latest + 1;
        self.mode_calls.latest = n;
        // The change answers for the reads before it.
        self.mode_calls.answered();
        self.mode_from = n;
        self.changes.push((n, now + ANSWER_WITHIN));
        // Named, so that the change stays with this session if another one opens before it arrives.
        let body = if self.session.is_empty() {
            json!({ "mode": mode.wire() })
        } else {
            json!({ "mode": mode.wire(), "id": self.session })
        }
        .to_string();
        let call = EngineCall::post("/api/session-mode", body);
        send(ctx, &self.inbox, Tag::Set(n, mode), call, keep_all);
    }

    /// Whether something that covered the window has just gone: Settings draws over it, and may have
    /// changed the lockdown.
    fn uncovered(&mut self, egui: &Context) -> bool {
        let top = egui.memory(egui::Memory::top_modal_layer);
        if top.is_some_and(|l| OWN_DIALOGS.iter().any(|name| l.id == Id::unique(name))) {
            return false;
        }
        std::mem::replace(&mut self.covered, top.is_some()) && top.is_none()
    }

    fn pump(&mut self, ctx: &AreaCtx<'_>, egui: &Context) {
        let now = egui.input(|i| i.time);
        // Another window may have changed it while this one was in the background.
        let back = egui.input(|i| i.events.contains(&egui::Event::WindowFocused(true)));
        if self.uncovered(egui) || back || self.policy.latest == 0 {
            self.policy.tries = 0;
            self.read_policy(ctx, now);
        } else if self.policy.due(now) {
            for lock in [&mut self.user_lock, &mut self.managed_lock] {
                if lock.from <= self.policy.latest {
                    lock.miss();
                }
            }
            self.read_policy(ctx, now);
        }
        for (tag, r) in take(&self.inbox) {
            let flag = |key: &str| r.as_ref().ok()?.get(key)?.as_bool();
            match tag {
                Tag::Gov(n) => self.land_lock(n, now, flag("only"), |s| &mut s.user_lock),
                Tag::Managed(n) => {
                    self.land_lock(n, now, flag("asksageOnly"), |s| &mut s.managed_lock);
                }
                Tag::Mode(n) if n >= self.mode_from => {
                    let newest = n == self.mode_calls.latest;
                    match r.as_ref().ok().and_then(Mode::of) {
                        Some(mode) => {
                            self.mode = Some(mode);
                            let id = r.as_ref().ok().and_then(|d| d.get("id")?.as_str());
                            id.unwrap_or_default().clone_into(&mut self.session);
                            self.mode_from = n + 1;
                            if newest {
                                self.mode_calls.answered();
                            }
                        }
                        None if newest => {
                            self.mode = None;
                            self.mode_calls.failed(now);
                        }
                        None => {}
                    }
                }
                Tag::Mode(_) => {}
                Tag::Set(n, asked) => self.land_change(ctx, n, asked, r),
            }
        }
        let out = self.changes.len();
        self.changes.retain(|c| now < c.1);
        if self.changes.len() < out {
            self.mode = None;
            self.stale_mode = true;
            not_changed(ctx, "The engine did not answer.".to_owned());
        }
        if self.locked() {
            if self.consent == Consent::NotDue {
                self.consent = Consent::Showing;
            }
            if self.changes.is_empty() {
                let late = self.mode_calls.due(now);
                if late && self.mode_calls.latest >= self.mode_from {
                    self.mode = None;
                }
                if self.stale_mode || late {
                    self.read_mode(ctx, now);
                }
            }
            self.mode_calls.wake(egui, now);
        } else if self.unlocked() {
            if self.consent == Consent::Showing {
                self.consent = Consent::NotDue;
            }
            self.confirm_search = false;
        }
        self.policy.wake(egui, now);
        for (_, at) in &self.changes {
            wake_at(egui, *at);
        }
        let unknown = self.mode_calls.in_doubt(now) || !self.changes.is_empty();
        let strip = match self.mode {
            _ if self.lock_unknown(now) => Some(Strip::LockUnknown),
            _ if !self.locked() => None,
            Some(Mode::Cui) => Some(Strip::Cui),
            None if unknown => Some(Strip::ModeUnknown),
            _ => None,
        };
        egui.data_mut(|d| d.insert_temp(Id::unique(BANNER_FLAG), strip));
    }

    fn land_lock(&mut self, n: u64, now: f64, on: Option<bool>, lock: fn(&mut Self) -> &mut Lock) {
        let latest = self.policy.latest;
        match on {
            Some(on) => lock(self).land(n, on),
            None if n == latest && lock(self).from <= n => {
                lock(self).miss();
                self.policy.failed(now);
            }
            None => {}
        }
        if self.user_lock.from > latest && self.managed_lock.from > latest {
            self.policy.answered();
        }
    }

    /// The engine answered a mode change, however late.
    fn land_change(&mut self, ctx: &AreaCtx<'_>, n: u64, asked: Mode, r: Result<Value, String>) {
        self.changes.retain(|c| c.0 != n);
        let got = r.as_ref().ok().and_then(Mode::of);
        if n >= self.mode_from {
            // Without an answer, what the engine holds is unknown until it is read again.
            self.mode = got;
            self.mode_from = n + 1;
        }
        // Another call came after it, or it failed: only a read tells what holds now.
        if self.mode_calls.latest != n || got.is_none() {
            self.stale_mode = true;
        }
        if got != Some(asked) {
            let why = r.err();
            not_changed(
                ctx,
                why.unwrap_or_else(|| "The engine kept the old mode.".to_owned()),
            );
        } else if asked == Mode::Search {
            ctx.toast(
                ToastOpts::new(
                    "Search enabled for this session",
                    "Web search is on for this chat. Do NOT select CUI datasets here.",
                )
                .tone(ToastTone::Ok)
                .timeout(4200.0),
            );
        }
    }

    /// `#modeToggle`: two segments in a pill, under lockdown.
    pub(super) fn toggle_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let egui = ui.ctx().clone();
        self.pump(ctx, &egui);
        if !self.locked() {
            if self.lock_unknown(egui.input(|i| i.time)) {
                tooltip(
                    badge_icon(ui, "shield", "Lockdown state unknown", Tone::Amber),
                    UNKNOWN_TIP,
                );
            }
            return;
        }
        let p = ctx.palette();
        let style = TypeStyle::new(11.0).weight(600.0);
        let segs = [
            (Mode::Cui, "shield", "CUI"),
            (Mode::Search, "search", "Search"),
        ];
        let texts = segs
            .map(|(_, _, label)| style.one_line(&egui, label, Color32::PLACEHOLDER, f32::INFINITY));
        // 9 + 12 icon + 4 + text + 9, 1 px apart, in 1 px padding and border.
        let widths = [texts[0].size().x + 34.0, texts[1].size().x + 34.0];
        let size = vec2(widths[0] + widths[1] + 5.0, 24.0);
        let (rect, group) = ui.allocate_exact_size(size, Sense::hover());
        group.widget_info(|| WidgetInfo::labeled(Role::Group, true, "Session mode"));
        let ground = Fill::from(Gradient::linear(180.0, color(p, "bg-1"), color(p, "bg-2")));
        fill_rect(ui.painter(), rect, 12.0, &ground);
        ui.painter().rect_stroke(
            rect,
            12.0,
            Stroke::new(1.0, color(p, "line")),
            StrokeKind::Inside,
        );
        let mut left = rect.left() + 2.0;
        let mut clicked = None;
        for (((mode, icon, label), text), w) in segs.into_iter().zip(texts).zip(widths) {
            let at = Rect::from_min_size(pos2(left, rect.top() + 2.0), vec2(w, 20.0));
            left += w + 1.0;
            let r = ui.interact(
                at,
                ui.scope_id().with(("lucid-mode", label)),
                Sense::click(),
            );
            let on = self.mode == Some(mode);
            let name = format!("{label} mode");
            r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, &name));
            let ink = match (on, mode) {
                (true, Mode::Cui) => color(p, "on-fill"),
                (true, Mode::Search) => color(p, "txt"),
                (false, _) if r.hovered() => color(p, "txt"),
                (false, _) => color(p, "txt-3"),
            };
            if on {
                let (top, bottom) = match mode {
                    Mode::Cui => ("violet", "violet-2"),
                    Mode::Search => ("bg-4", "bg-3"),
                };
                let fill = Fill::from(Gradient::linear(180.0, color(p, top), color(p, bottom)));
                fill_rect(ui.painter(), at, 10.0, &fill);
            }
            let icon_at =
                Rect::from_min_size(pos2(at.left() + 9.0, at.center().y - 6.0), vec2(12.0, 12.0));
            paint_icon(ui.painter(), icon_at, icon, ink);
            let y = at.center().y - text.size().y / 2.0;
            ui.painter()
                .galley_with_override_text_color(pos2(icon_at.right() + 4.0, y), text, ink);
            if r.has_focus() {
                ui.painter().rect_stroke(
                    at,
                    10.0,
                    Stroke::new(2.0, color(p, "accent")),
                    StrokeKind::Outside,
                );
            }
            if tooltip(r.on_hover_cursor(CursorIcon::PointingHand), MODE_TIP).clicked() {
                clicked = Some(mode);
            }
        }
        match clicked {
            Some(Mode::Search) if self.mode != Some(Mode::Search) => self.confirm_search = true,
            // Also while a change to Search is out.
            Some(Mode::Cui) if self.mode != Some(Mode::Cui) || !self.changes.is_empty() => {
                self.set_mode(ctx, egui.input(|i| i.time), Mode::Cui);
            }
            _ => {}
        }
    }

    /// The consent banner and the search warning.
    pub(super) fn dialogs(&mut self, egui: &Context, ctx: &AreaCtx<'_>) {
        let consent = self.consent == Consent::Showing;
        // The one on top: the consent notice.
        let top = if consent { "consent" } else { "search" };
        if !self.modal_open() {
            return;
        }
        let rule = settling(egui, place(), top);
        if self.confirm_search {
            let rule = if consent { Settling::covered() } else { rule };
            self.search_dialog(egui, ctx, rule);
        }
        if consent {
            self.dod_dialog(egui, rule);
        }
    }

    fn search_dialog(&mut self, egui: &Context, ctx: &AreaCtx<'_>, rule: Settling) {
        let mut open = true;
        let answer = Dialog::new(Id::unique("lucid-search-confirm"), "Switch to Search mode")
            .width(440.0)
            .settling(rule)
            .show(egui, &mut open, |ui| {
                heading(ui, ctx.palette(), "search", "Enable web search for this session?");
                ui.label("Web search will be enabled for this chat. Are you currently in a session grounded on CUI datasets?");
                lucid_ui_kit::parts::dialog_actions(
                    ui,
                    [
                        Button::new("Yes - CUI is here").kind(ButtonKind::Danger),
                        Button::new("No - enable Search").kind(ButtonKind::Ok).icon("check"),
                    ],
                )
            })
            .flatten();
        match answer {
            Some(0) => ctx.toast(
                ToastOpts::new(
                    "Keep this session in CUI",
                    "Do not run web search in a CUI thread (spillage risk). Open a NEW chat session, switch IT to Search for non-CUI lookups, then come back to this one.",
                )
                .tone(ToastTone::Warn)
                .timeout(8000.0),
            ),
            Some(_) => self.set_mode(ctx, egui.input(|i| i.time), Mode::Search),
            None => {}
        }
        if answer.is_some() || !open {
            self.confirm_search = false;
        }
    }

    /// The consent banner closes on its button (STIG).
    fn dod_dialog(&mut self, egui: &Context, rule: Settling) {
        // The notice scrolls and the button below it stays in sight.
        let room = (egui.content_rect().height() * 0.86 - DOD_REST).max(64.0);
        let agreed = Dialog::new(Id::unique("lucid-dod"), DOD_TITLE)
            .width(640.0)
            .settling(rule)
            .show(egui, &mut true, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (at, _) = ui.allocate_exact_size(vec2(15.0, 15.0), Sense::hover());
                    let ink = ui.visuals().text_color();
                    paint_icon(ui.painter(), at, "shield", ink);
                    // Painted only: the dialog itself carries this name.
                    let room = ui.available_width();
                    let title = PANEL_TITLE.one_line(egui, DOD_TITLE, ink, room);
                    let (at, _) = ui.allocate_exact_size(title.size(), Sense::hover());
                    ui.painter().galley(at.min, title, ink);
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(room)
                    .min_scrolled_height(room)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.label(DOD_INTRO);
                        for item in DOD_ITEMS {
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                ui.label("\u{2022}");
                                ui.add(egui::Label::new(item).wrap());
                            });
                        }
                    });
                ui.separator();
                lucid_ui_kit::widgets::one_line_label(ui, "You must acknowledge to continue.");
                lucid_ui_kit::parts::dialog_actions(
                    ui,
                    [Button::new("OK - I Agree")
                        .kind(ButtonKind::Ok)
                        .icon("check")],
                )
            })
            .flatten();
        if agreed.is_some() {
            self.consent = Consent::Agreed;
        }
    }
}

fn not_changed(ctx: &AreaCtx<'_>, why: String) {
    ctx.toast(ToastOpts::new("Session mode not changed", why).tone(ToastTone::Danger));
}

fn color(p: &Palette, token: &str) -> Color32 {
    p.color(token).unwrap_or(Color32::GRAY)
}

/// `.fb-head`: an icon and a title on one line.
fn heading(ui: &mut Ui, p: &Palette, icon: &str, title: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (at, _) = ui.allocate_exact_size(vec2(15.0, 15.0), Sense::hover());
        paint_icon(ui.painter(), at, icon, color(p, "accent-2"));
        lucid_ui_kit::widgets::one_line_label(ui, title);
    });
    ui.separator();
}

/// `#cuiBanner`: the violet strip over the conversation while the session is in CUI mode under
/// lockdown, or what the engine has not said yet. Draws nothing otherwise.
#[expect(
    clippy::many_single_char_names,
    clippy::similar_names,
    reason = "painting coordinates"
)]
pub fn banner(ui: &mut Ui, p: &Palette) {
    let strip = ui
        .ctx()
        .data(|d| d.get_temp::<Option<Strip>>(Id::unique(BANNER_FLAG)));
    let (head, rest, tip) = match strip.flatten() {
        None => return,
        Some(Strip::Cui) => (
            "CUI MODE",
            " - Controlled Unclassified Information - web search disabled",
            BANNER_TIP,
        ),
        Some(Strip::ModeUnknown) => (
            "MODE UNKNOWN",
            " - CUI lockdown is on - treat this session as CUI",
            MODE_UNKNOWN_TIP,
        ),
        Some(Strip::LockUnknown) => (
            "LOCKDOWN UNKNOWN",
            " - treat this session as CUI",
            UNKNOWN_TIP,
        ),
    };
    Panel::top("lucid-cui-banner")
        .frame(Frame::NONE)
        .exact_size(33.0)
        .resizable(false)
        .show_separator_line(false)
        .show(ui, |ui| {
            let rect = ui.max_rect();
            let violet = color(p, "violet");
            let base = color(p, "bg-1");
            let mix = |share| lucid_ui_kit::paint::mix(violet, share, base);
            fill_rect(
                ui.painter(),
                rect,
                0.0,
                &Fill::from(Gradient::linear(90.0, mix(0.26), mix(0.12))),
            );
            let line = lucid_ui_kit::paint::mix(violet, 0.5, color(p, "line"));
            ui.painter()
                .hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, line));
            let style = TypeStyle::new(12.0).weight(600.0);
            let egui = ui.ctx().clone();
            let strong = style.weight(700.0).spacing(0.7).one_line(
                &egui,
                head,
                color(p, "on-fill"),
                f32::INFINITY,
            );
            let room = (rect.width() - 28.0 - 22.0 - strong.size().x).max(0.0);
            let text = format!("{head}{rest}");
            let rest = style.one_line(&egui, rest, color(p, "violet-txt"), room);
            let w = 14.0 + 8.0 + strong.size().x + rest.size().x;
            let mut x = rect.center().x - w / 2.0;
            let y = rect.center().y;
            let icon = Rect::from_min_size(pos2(x, y - 7.0), vec2(14.0, 14.0));
            paint_icon(ui.painter(), icon, "shield", color(p, "violet-ic"));
            x += 22.0;
            for g in [strong, rest] {
                let width = g.size().x;
                ui.painter()
                    .galley(pos2(x, y - g.size().y / 2.0), g, color(p, "violet-txt"));
                x += width;
            }
            let r = ui.interact(rect, ui.scope_id().with("cui"), Sense::hover());
            r.widget_info(|| WidgetInfo::labeled(Role::Label, true, &text));
            tooltip(r, tip);
        });
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use serde_json::{Value, json};

    use super::{CuiSession, Mode};
    use crate::areas::{AreaCtx, Engine, EngineCall, EngineReply, Method, Requests};

    /// Lockdown is on; a mode change waits until it is taken out of `parked`.
    #[derive(Default)]
    struct Fake {
        parked: RefCell<Vec<EngineReply>>,
        posts: RefCell<Vec<String>>,
        mode: RefCell<&'static str>,
    }

    impl std::fmt::Debug for Fake {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("Fake")
        }
    }

    impl Engine for Fake {
        fn call(&self, call: EngineCall, reply: EngineReply) {
            if call.method == Method::Post {
                self.posts.borrow_mut().push(call.body.unwrap_or_default());
                self.parked.borrow_mut().push(reply);
                return;
            }
            reply(Ok(match call.path.as_str() {
                "/api/asksage" => r#"{"ok":true,"data":{"only":true}}"#.to_owned(),
                "/api/managed" => r#"{"ok":true,"data":{"asksageOnly":false}}"#.to_owned(),
                _ => answer(*self.mode.borrow()),
            }));
        }

        fn is_running(&self) -> bool {
            true
        }
    }

    fn answer(mode: &str) -> String {
        format!(r#"{{"ok":true,"data":{{"id":"s","mode":"{mode}"}}}}"#)
    }

    #[test]
    fn a_change_names_the_session_whose_mode_was_read() {
        let fake = Fake::default();
        *fake.mode.borrow_mut() = "cui";
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &fake);
        let egui = egui::Context::default();
        let mut cui = CuiSession::default();
        cui.pump(&ctx, &egui);
        cui.pump(&ctx, &egui);
        cui.set_mode(&ctx, 0.0, Mode::Search);
        let sent: Value = serde_json::from_str(&fake.posts.borrow()[0]).expect("json");
        assert_eq!(sent, json!({ "id": "s", "mode": "search" }));
    }

    #[test]
    fn a_change_answered_after_the_session_changed_says_nothing_about_the_new_one() {
        let fake = Fake::default();
        *fake.mode.borrow_mut() = "cui";
        let q = Requests::default();
        let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &q, &fake);
        let egui = egui::Context::default();
        let mut cui = CuiSession::default();
        cui.pump(&ctx, &egui);
        cui.pump(&ctx, &egui);
        assert_eq!(cui.mode, Some(Mode::Cui));

        cui.confirm_search = true;
        cui.set_mode(&ctx, 0.0, Mode::Search);
        cui.session_changed();
        assert!(
            !cui.confirm_search,
            "the question was about the old session"
        );
        cui.pump(&ctx, &egui);
        assert_eq!(cui.mode, None, "no read while the change is out");
        let reply = fake.parked.borrow_mut().remove(0);
        reply(Ok(answer("search")));
        cui.pump(&ctx, &egui);
        assert_ne!(cui.mode, Some(Mode::Search));
        cui.pump(&ctx, &egui);
        assert_eq!(cui.mode, Some(Mode::Cui), "read again");
        assert_eq!(q.take_toasts().len(), 1, "and the change is told");
    }
}
