// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! CUI lockdown as the session sees it (`app.ts` `showDodBanner`, `loadSessionMode`,
//! `renderSessionMode`, `applySessionMode`, `confirmSwitchToSearch`).
//!
//! The toggle shows once `/api/asksage` or `/api/managed` says lockdown is on, the banner once
//! `/api/session-mode` says the session is in CUI mode, and a mode change shows the engine's
//! answer.

use egui::{
    Color32, Context, CursorIcon, Frame, Id, Panel, Rect, Role, Sense, Stroke, StrokeKind, Ui,
    WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::paint::{Fill, Gradient, fill_rect, paint_icon};
use lucid_ui_kit::parts::{Button, ButtonKind, Dialog};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::type_scale::TypeStyle;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::{Value, json};

use super::{Inbox, keep_all, send, take};
use crate::areas::{AreaCtx, EngineCall};

/// egui data key: one of this area's dialogs is up.
pub(super) const MODAL_FLAG: &str = "lucid-onboarding-modal";
/// egui data key: the session is in CUI mode under lockdown.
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

const MODE_TIP: &str = "CUI vs Search mode|In CUI mode there is NO web search (spillage risk). To search the web, open another chat session and switch it to Search - never run search in a CUI thread.";
const BANNER_TIP: &str = "CUI session|Controlled Unclassified Information handling. Web search is disabled to prevent spillage. To search the web, open another chat session and switch it to Search mode.";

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
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent flags of one session"
)]
pub(super) struct CuiSession {
    inbox: Inbox<Tag>,
    started: bool,
    policy_read: u64,
    mode_read: u64,
    /// `/api/asksage` `only`; `None` until answered or after a failed read.
    user_lock: Option<bool>,
    managed_lock: Option<bool>,
    mode: Option<Mode>,
    /// Something covered the window last frame: Settings may have changed the lockdown.
    covered: bool,
    stale_mode: bool,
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
        self.user_lock == Some(true) || self.managed_lock == Some(true)
    }

    pub(super) fn session_changed(&mut self) {
        self.mode = None;
        self.stale_mode = true;
    }

    /// The engine answered the first-run setup: lockdown is on.
    pub(super) fn lockdown_turned_on(&mut self) {
        self.user_lock = Some(true);
        self.policy_read += 1;
        self.stale_mode = true;
    }

    pub(super) fn modal_open(&self) -> bool {
        self.consent == Consent::Showing || self.confirm_search
    }

    fn read_policy(&mut self, ctx: &AreaCtx<'_>) {
        self.policy_read += 1;
        let n = self.policy_read;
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

    fn read_mode(&mut self, ctx: &AreaCtx<'_>) {
        self.stale_mode = false;
        self.mode_read += 1;
        let call = EngineCall::get("/api/session-mode");
        send(ctx, &self.inbox, Tag::Mode(self.mode_read), call, keep_all);
    }

    fn set_mode(&mut self, ctx: &AreaCtx<'_>, mode: Mode) {
        self.mode_read += 1;
        let body = json!({ "mode": mode.wire() }).to_string();
        let call = EngineCall::post("/api/session-mode", body);
        send(
            ctx,
            &self.inbox,
            Tag::Set(self.mode_read, mode),
            call,
            keep_all,
        );
    }

    fn pump(&mut self, ctx: &AreaCtx<'_>, egui: &Context) {
        if !std::mem::replace(&mut self.started, true) {
            self.read_policy(ctx);
        }
        // Settings draws over the window; when it closes, the lockdown may have changed.
        let covered = egui.memory(|m| m.top_modal_layer().is_some()) && !self.modal_open();
        if std::mem::replace(&mut self.covered, covered) && !covered {
            self.read_policy(ctx);
        }
        for (tag, r) in take(&self.inbox) {
            let flag = |key: &str| {
                r.as_ref()
                    .ok()
                    .and_then(|d| d.get(key))
                    .and_then(Value::as_bool)
            };
            match tag {
                Tag::Gov(n) if n == self.policy_read => self.user_lock = flag("only"),
                Tag::Managed(n) if n == self.policy_read => {
                    self.managed_lock = flag("asksageOnly");
                }
                Tag::Mode(n) if n == self.mode_read => {
                    self.mode = r.as_ref().ok().and_then(Mode::of);
                }
                Tag::Set(n, asked) if n == self.mode_read => {
                    let got = r.as_ref().ok().and_then(Mode::of);
                    if got == Some(asked) {
                        self.mode = got;
                        if asked == Mode::Search {
                            ctx.toast(
                                ToastOpts::new(
                                    "Search enabled for this session",
                                    "Web search is on for this chat. Do NOT select CUI datasets here.",
                                )
                                .tone(ToastTone::Ok)
                                .timeout(4200.0),
                            );
                        }
                    } else {
                        // What the engine holds now is unknown until it is read again.
                        self.mode = None;
                        self.stale_mode = true;
                        let why = r
                            .err()
                            .unwrap_or_else(|| "The engine kept the old mode.".to_owned());
                        ctx.toast(
                            ToastOpts::new("Session mode not changed", why).tone(ToastTone::Danger),
                        );
                    }
                }
                Tag::Gov(_) | Tag::Managed(_) | Tag::Mode(_) | Tag::Set(..) => {}
            }
        }
        if self.locked() {
            if self.consent == Consent::NotDue {
                self.consent = Consent::Showing;
            }
            if self.stale_mode {
                self.read_mode(ctx);
            }
        }
        let banner = self.locked() && self.mode == Some(Mode::Cui);
        egui.data_mut(|d| d.insert_temp(Id::unique(BANNER_FLAG), banner));
    }

    /// `#modeToggle`: two segments in a pill, under lockdown.
    pub(super) fn toggle_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let egui = ui.ctx().clone();
        self.pump(ctx, &egui);
        if !self.locked() {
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
            Some(Mode::Cui) if self.mode != Some(Mode::Cui) => self.set_mode(ctx, Mode::Cui),
            _ => {}
        }
    }

    /// The consent banner and the search warning.
    pub(super) fn dialogs(&mut self, egui: &Context, ctx: &AreaCtx<'_>) {
        if self.confirm_search {
            self.search_dialog(egui, ctx);
        }
        if self.consent == Consent::Showing {
            self.dod_dialog(egui);
        }
    }

    fn search_dialog(&mut self, egui: &Context, ctx: &AreaCtx<'_>) {
        let mut open = true;
        let answer = Dialog::new(Id::unique("lucid-search-confirm"), "Switch to Search mode")
            .width(440.0)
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
            Some(_) => self.set_mode(ctx, Mode::Search),
            None => {}
        }
        if answer.is_some() || !open {
            self.confirm_search = false;
        }
    }

    /// The consent banner closes on its button (STIG).
    fn dod_dialog(&mut self, egui: &Context) {
        let mut open = true;
        let agreed = Dialog::new(Id::unique("lucid-dod"), DOD_TITLE)
            .width(640.0)
            .show(egui, &mut open, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (at, _) = ui.allocate_exact_size(vec2(15.0, 15.0), Sense::hover());
                    paint_icon(ui.painter(), at, "shield", ui.visuals().text_color());
                    lucid_ui_kit::widgets::one_line_label(ui, DOD_TITLE);
                });
                ui.separator();
                ui.label(DOD_INTRO);
                for item in DOD_ITEMS {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.label("\u{2022}");
                        ui.add(egui::Label::new(item).wrap());
                    });
                }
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
/// lockdown. Draws nothing otherwise.
#[expect(
    clippy::many_single_char_names,
    clippy::similar_names,
    reason = "painting coordinates"
)]
pub fn banner(ui: &mut Ui, p: &Palette) {
    if ui.ctx().data(|d| d.get_temp(Id::unique(BANNER_FLAG))) != Some(true) {
        return;
    }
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
                "CUI MODE",
                color(p, "on-fill"),
                f32::INFINITY,
            );
            let room = (rect.width() - 28.0 - 22.0 - strong.size().x).max(0.0);
            let rest = style.one_line(
                &egui,
                " - Controlled Unclassified Information - web search disabled",
                color(p, "violet-txt"),
                room,
            );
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
            r.widget_info(|| {
                WidgetInfo::labeled(
                    Role::Label,
                    true,
                    "CUI MODE - Controlled Unclassified Information - web search disabled",
                )
            });
            tooltip(r, BANNER_TIP);
        });
}
