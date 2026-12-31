// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the Session Share dock draws (`app.ts` `shareBodyHtml`): relay setup, ready, and live
//! with its invite links and roster. The small parts here also serve the join dock.

use egui::text::LayoutJob;
use egui::{
    Align, Color32, CornerRadius, Frame, Id, Label, Layout, Margin, Rect, Response, Role,
    ScrollArea, Sense, Stroke, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};
use lucid_api::remote::{CollabParticipant, CollabRelay, CollabShareStatus};
use lucid_relay_client::qr::encode_qr;
use lucid_ui_kit::clip::report_clip;
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::{alpha, box_shadows, mix, paint_icon};
use lucid_ui_kit::parts::{Button, ButtonKind, TextInput};
use lucid_ui_kit::type_scale::{BUTTON_LARGE, LABEL, NOTE, ROW, SMALL, TypeStyle};
use lucid_ui_kit::widgets::ToastOpts;

use super::dock::{self, Content, First, Sections, Tag, live_dot};
use super::host::Host;
use super::links::{self, Invite};
use super::share::{Busy, Share};
use crate::areas::chat::parts::guest::GuestsHold;
use crate::areas::{AreaCtx, ShellEvent};
use crate::old_window::{Place, button_to};

const UNREACHABLE: &str = "Couldn't reach the backend. Is the GUI server running?";

/// A run of text in a paragraph.
#[derive(Debug, Clone, Copy)]
pub(super) enum Part<'a> {
    Plain(&'a str),
    Strong(&'a str),
}

fn paragraph(ui: &Ui, style: TypeStyle, ink: Color32, parts: &[Part<'_>]) -> LayoutJob {
    let mut job = LayoutJob::default();
    for part in parts {
        let (text, style) = match part {
            Part::Plain(t) => (t, style),
            Part::Strong(t) => (t, style.weight(700.0)),
        };
        job.append(text, 0.0, style.format(ui.ctx(), ink));
    }
    job
}

/// A wrapped paragraph: one label, however many runs it has.
pub(super) fn text(ui: &mut Ui, style: TypeStyle, ink: Color32, parts: &[Part<'_>]) -> Response {
    let job = paragraph(ui, style, ink, parts);
    ui.add(Label::new(job).wrap())
}

/// `.share-hint`.
pub(super) fn hint(ui: &mut Ui, words: &str) {
    let ink = look(ui.ctx()).txt_3;
    ui.add_space(8.0);
    text(ui, SMALL, ink, &[Part::Plain(words)]);
}

/// `.share-serve-hint` under the address picker.
pub(super) fn serve_hint(ui: &mut Ui) {
    let ink = look(ui.ctx()).txt_3;
    ui.add_space(7.0);
    let words = [
        Part::Plain("Defaults to a "),
        Part::Strong("LAN"),
        Part::Plain("/"),
        Part::Strong("VPN"),
        Part::Plain(
            " address so a peer on your network reaches you directly; loopback (bottom of the list) reaches only this machine or a guest over a tunnel/VPN. A LAN bind may require an admin allowlist.",
        ),
    ];
    text(ui, LABEL.line(1.5), ink, &words);
}

/// A line of icon and text: the icon keeps its place, the text wraps beside it.
fn iconed(ui: &mut Ui, icon: &str, ink: Color32, style: TypeStyle, words: &[Part<'_>]) {
    let color = look(ui.ctx()).txt_2;
    let at = ui.cursor().min;
    let out = Frame::new()
        .inner_margin(Margin {
            left: 20,
            ..Margin::ZERO
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            text(ui, style, color, words);
        });
    let y = out.response.rect.top() + style.line_px() / 2.0;
    let at = Rect::from_center_size(pos2(at.x + 6.5, y), Vec2::splat(13.0));
    paint_icon(ui.painter(), at, icon, ink);
}

/// `.share-caution`: what to look out for.
pub(super) fn caution(ui: &mut Ui, words: &str) {
    let ink = look(ui.ctx()).amber;
    ui.add_space(7.0);
    iconed(ui, "info", ink, LABEL.line(1.5), &[Part::Plain(words)]);
}

/// `.share-setup-note`, `.share-ready-note`: a boxed line.
fn boxed_note(ui: &mut Ui, icon: &str, add: impl FnOnce(&mut Ui)) -> Rect {
    let l = look(ui.ctx());
    let out = Frame::new()
        .fill(l.bg_2)
        .stroke(Stroke::new(1.0, l.line))
        .corner_radius(9)
        .inner_margin(Margin {
            left: 31,
            right: 11,
            top: 9,
            bottom: 9,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            add(ui);
        });
    let rect = out.response.rect;
    let at = pos2(rect.left() + 18.5, rect.top() + 10.0 + NOTE.line_px() / 2.0);
    let at = Rect::from_center_size(at, Vec2::splat(13.0));
    paint_icon(ui.painter(), at, icon, l.accent_2);
    rect
}

/// The accessible name of [`why_note`]'s box.
const WHY_NOTE: &str = "Why sharing is off";

/// A note that says why sharing is off: room around it, and a box the spacing audit sees.
fn why_note(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.add_space(6.0);
    let rect = boxed_note(ui, "shield", add);
    // Named, so that the spacing test finds its box.
    let id = ui.scope_id().with(("why-note", ui.next_auto_id()));
    ui.interact(rect, id, Sense::hover())
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, true, WHY_NOTE));
    ui.add_space(6.0);
}

/// `.share-lbl`.
pub(super) fn label(ui: &mut Ui, words: &str) {
    let ink = look(ui.ctx()).txt_2;
    ui.add_space(12.0);
    SMALL.weight(600.0).line_label(ui, words, ink);
    ui.add_space(5.0);
}

/// `.share-lbl-phone`, `.share-lbl-desktop`: the same with a glyph before it.
fn icon_label(ui: &mut Ui, icon: &str, tint: Color32, words: &str) {
    ui.add_space(12.0);
    let ink = look(ui.ctx()).txt_2;
    let style = SMALL.weight(600.0);
    let room = ui.available_width() - 18.0;
    let g = style.one_line(ui.ctx(), words, ink, room);
    let (rect, r) = ui.allocate_exact_size(vec2(room + 18.0, g.size().y), Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, words));
    let at = pos2(rect.left() + 6.0, rect.center().y);
    let at = Rect::from_center_size(at, Vec2::splat(12.0));
    paint_icon(ui.painter(), at, icon, tint);
    ui.painter().galley(rect.min + vec2(18.0, 0.0), g, ink);
    lucid_ui_kit::widgets::tooltip(r, words);
    ui.add_space(5.0);
}

/// `.share-serve-lbl`.
pub(super) fn fields_label(ui: &mut Ui, words: &str) {
    let ink = look(ui.ctx()).txt_2;
    ui.add_space(9.0);
    LABEL.weight(600.0).line_label(ui, words, ink);
    ui.add_space(5.0);
}

/// `.share-link-input`.
pub(super) fn input<'a>(value: &'a mut String, name: &'a str) -> TextInput<'a> {
    TextInput::new(value, name).mono()
}

/// `.share-check`: a checkbox at the first line of words that wrap. True when it was pressed.
pub(super) fn check(ui: &mut Ui, on: &mut bool, words: &[Part<'_>]) -> bool {
    /// A native checkbox, `margin-top: 2px`, and `gap: 8px`.
    const BOX: f32 = 14.0;
    let l = look(ui.ctx());
    ui.add_space(10.0);
    let mut job = paragraph(ui, NOTE.line(1.5), l.txt_2, words);
    job.wrap.max_width = ui.available_width() - BOX - 8.0;
    let name = job.text.clone();
    let galley = ui.painter().layout_job(job);
    let size = vec2(ui.available_width(), galley.size().y);
    let (rect, mut r) = ui.allocate_exact_size(size, Sense::click());
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, ui.is_enabled(), *on, &name));
    let at = Rect::from_min_size(rect.min + vec2(0.0, 2.5), Vec2::splat(BOX));
    let painter = ui.painter();
    if r.has_focus() {
        box_shadows(painter, at, 4.0, l.ring.iter());
    }
    let (fill, line) = match (*on, r.hovered()) {
        (true, _) => (l.accent, l.accent),
        (false, true) => (l.bg_0, l.txt_3),
        (false, false) => (l.bg_0, l.txt_4),
    };
    painter.rect(
        at,
        4.0,
        fill,
        Stroke::new(1.0, line),
        egui::StrokeKind::Inside,
    );
    if *on {
        paint_icon(painter, at.shrink(2.0), "check", l.on_fill);
    }
    painter.galley(rect.min + vec2(BOX + 8.0, 0.0), galley, l.txt_2);
    ui.add_space(2.0);
    r.on_hover_cursor(egui::CursorIcon::PointingHand).changed()
}

/// `.dock-foot`: buttons at the right end, last one outermost. Returns the index of the pressed.
pub(super) fn foot(ui: &mut Ui, buttons: &[(Button<'_>, bool)]) -> Option<usize> {
    let mut pressed = None;
    ui.add_space(6.0);
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 28.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for (i, (button, enabled)) in buttons.iter().enumerate().rev() {
                if ui
                    .add_enabled(*enabled, button.clone().in_dialog())
                    .clicked()
                {
                    pressed = Some(i);
                }
            }
        },
    );
    ui.add_space(8.0);
    pressed
}

/// `.share-loading`, `.share-err`.
fn state_line(ui: &mut Ui, icon: &str, ink: Color32, words: &str) {
    ui.add_space(10.0);
    iconed(ui, icon, ink, ROW, &[Part::Plain(words)]);
    ui.add_space(10.0);
}

/// The Session Share dock.
#[derive(Debug)]
pub(super) struct ShareDock<'a> {
    pub(super) share: &'a mut Share,
    pub(super) host: &'a mut Host,
    /// The participants list hangs open under the head.
    pub(super) people: &'a mut bool,
    /// "Join someone else's session" was pressed.
    pub(super) join: bool,
}

/// `.share-dock-cta`: 8 px around a button, and the line above.
const CTA_H: f32 = 43.0;

impl Content for ShareDock<'_> {
    fn title(&self) -> String {
        "Session Share".to_owned()
    }

    fn head(&mut self, ui: &mut Ui) {
        let l = look(ui.ctx());
        let n = self.share.guests().len();
        if dock::count_button(ui, n, self.share.live(), *self.people) {
            *self.people = !*self.people;
        }
        if self.share.cached {
            let style = lucid_ui_kit::type_scale::TINY.weight(600.0);
            style.line_label(ui, "updating\u{2026}", l.txt_4);
        }
    }

    fn body(&mut self, ui: &mut Ui, sections: &mut Sections<'_>, ctx: &AreaCtx<'_>) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let all = ui.max_rect();
        let live = ctx.engine().is_running() && self.share.live();
        // Stop stays in view under the scrolled links.
        let stop_h = if live { 44.0 } else { 0.0 };
        let cta = all.with_min_y(all.bottom() - CTA_H);
        let stop = Rect::from_min_max(pos2(all.left(), cta.top() - stop_h), cta.right_top());
        let scroll = all.with_max_y(stop.top());
        ui.scope_builder(UiBuilder::new().max_rect(scroll), |ui| {
            ScrollArea::vertical()
                .id_salt("share-body")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    report_clip(ui);
                    let pad = Margin::symmetric(12, 10);
                    Frame::new().inner_margin(pad).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        self.content(ui, sections, ctx);
                    });
                });
        });
        if live {
            let inner = UiBuilder::new().max_rect(stop.shrink2(vec2(12.0, 4.0)));
            ui.scope_builder(inner, |ui| {
                let stopping = self.share.busy == Some(Busy::Stopping);
                let words = if stopping {
                    "Stopping\u{2026}"
                } else {
                    "Stop sharing"
                };
                let button = Button::new(words).kind(ButtonKind::Danger).icon("close");
                if foot(ui, &[(button, self.share.busy.is_none())]).is_some() {
                    self.share.stop(ctx);
                    // Before the frame in which the running turn may end.
                    if self.share.busy == Some(Busy::Stopping) {
                        ctx.raise(ShellEvent::of(GuestsHold(true)));
                    }
                }
            });
        }
        dock::foot_line(ui, cta);
        let inner = cta.shrink2(vec2(12.0, 8.0));
        let words = "Join someone else's session";
        let w = BUTTON_LARGE.one_line(ui.ctx(), words, Color32::WHITE, inner.width());
        let left = (inner.center().x - f32::midpoint(w.size().x, 26.0)).max(inner.left());
        let inner = UiBuilder::new().max_rect(inner.with_min_x(left));
        ui.scope_builder(inner, |ui| {
            self.join |= ui.add(Button::new(words).icon("eye")).clicked();
        });
    }

    fn over(&mut self, ui: &mut Ui, dock: Rect) {
        if *self.people {
            people(ui, dock, self.share.guests());
        }
    }
}

impl ShareDock<'_> {
    fn content(&mut self, ui: &mut Ui, sections: &mut Sections<'_>, ctx: &AreaCtx<'_>) {
        let l = look(ui.ctx());
        if !ctx.engine().is_running() {
            state_line(ui, "info", l.amber, UNREACHABLE);
        } else if self.share.live() {
            live(ui, sections, ctx, self.share);
        } else if let Some(why) = &self.share.unread {
            // What is shared is unknown, so there is no Start.
            state_line(ui, "info", l.amber, &format!("{UNREACHABLE} {why}"));
        } else {
            ended(ui, self.share);
            self.host.draw(ui, sections, ctx);
            idle(ui, sections, ctx, self.share);
        }
    }
}

/// Why the relay check ended the last share (`ended` in `composeBody`).
fn ended(ui: &mut Ui, share: &Share) {
    let why = share.status.as_ref().and_then(|s| s.share_ended.as_deref());
    if let Some(why) = why.filter(|w| !w.is_empty()) {
        let ink = look(ui.ctx()).txt_2;
        why_note(ui, |ui| {
            let words = [Part::Plain("Sharing stopped: "), Part::Plain(why)];
            text(ui, NOTE.line(1.5), ink, &words);
        });
    }
}

fn idle(ui: &mut Ui, sections: &mut Sections<'_>, ctx: &AreaCtx<'_>, share: &mut Share) {
    let Some(status) = &share.status else {
        let ink = look(ui.ctx()).txt_3;
        state_line(ui, "refresh", ink, "Loading\u{2026}");
        return;
    };
    match status.relay.clone() {
        Some(relay) if !share.form.changing => ready(ui, sections, ctx, share, &relay),
        _ => setup(ui, sections, ctx, share),
    }
}

fn setup(ui: &mut Ui, sections: &mut Sections<'_>, ctx: &AreaCtx<'_>, share: &mut Share) {
    let configured = share.status.as_ref().is_some_and(|s| s.relay.is_some());
    // P-COLLAB.22: hosting policy withholds the relay, and says why.
    let refused = share
        .status
        .as_ref()
        .and_then(|s| s.relay_refused.as_deref())
        .filter(|why| !why.is_empty());
    sections.show(ui, "sec-relay-setup", "Relay setup", First::Open, |ui| {
        if let Some(why) = refused {
            let ink = look(ui.ctx()).txt_2;
            for words in [why, "Enter a relay your organization approves."] {
                why_note(ui, |ui| {
                    text(ui, NOTE.line(1.5), ink, &[Part::Plain(words)]);
                });
            }
        } else if !configured {
            let words = [
                Part::Plain("No relay is configured yet. Use your own "),
                Part::Strong("self-hosted"),
                Part::Plain(
                    " relay for a sovereign, air-gapped posture, or opt into the public one.",
                ),
            ];
            let ink = look(ui.ctx()).txt_2;
            boxed_note(ui, "shield", |ui| {
                text(ui, NOTE.line(1.5), ink, &words);
            });
        }
        let name = if refused.is_some() {
            "Relay URL"
        } else {
            "Self-hosted relay URL"
        };
        label(ui, name);
        ui.add(input(&mut share.form.url, name).hint("wss://relay.your-org.internal"));
        ui.add_space(4.0);
        let words = [Part::Plain(
            "Use the public relay (my.omp.sh) instead - fine for a quick demo, not for sensitive work.",
        )];
        check(ui, &mut share.form.public_opt_in, &words);
        if let Some(error) = &share.form.error {
            let ink = look(ui.ctx()).red;
            ui.add_space(6.0);
            text(ui, LABEL, ink, &[Part::Plain(error)]);
        }
    });
    let idle = share.busy.is_none();
    let saving = share.busy == Some(Busy::Saving);
    let save = Button::new(if saving {
        "Saving\u{2026}"
    } else {
        "Save relay"
    })
    .kind(ButtonKind::Ok)
    .icon("check");
    if configured {
        match foot(
            ui,
            &[(Button::new("Keep current relay"), idle), (save, idle)],
        ) {
            Some(0) => share.close_form(),
            Some(_) => share.save_relay(ctx),
            None => {}
        }
    } else if foot(ui, &[(save, idle)]).is_some() {
        share.save_relay(ctx);
    }
}

fn ready(
    ui: &mut Ui,
    sections: &mut Sections<'_>,
    ctx: &AreaCtx<'_>,
    share: &mut Share,
    relay: &CollabRelay,
) {
    let gated = relay.gated == Some(true);
    let first = if gated { First::Open } else { First::Folded };
    sections.show(ui, "sec-relay", "Relay", first, |ui| {
        let ink = look(ui.ctx()).txt_2;
        boxed_note(ui, "check", |ui| {
            let words = [Part::Plain("Relay ready: "), Part::Strong(&relay.label)];
            text(ui, NOTE.line(1.5), ink, &words);
            source_tag(ui, &relay.source);
        });
        if gated {
            caution(
                ui,
                "This relay needs a signed-in account, and signing in is not in this app yet. Change to a self-hosted relay, or share from the Electron app.",
            );
            let place = Place::new("Share session (live)", "share");
            button_to(ui, ctx, "Sign in and share", place);
        }
    });
    let idle = share.busy.is_none() && !share.cached;
    let change = Button::new("Change relay").icon("sliders");
    if gated {
        if foot(ui, &[(change, idle)]).is_some() {
            share.form.changing = true;
        }
        return;
    }
    sections.show(ui, "sec-options", "Sharing options", First::Open, |ui| {
        // Not "your approvals": in full auto a guest's prompt may run without one, as the switch says.
        let words = [
            Part::Strong("Let a guest drive this session"),
            Part::Plain(
                " (edit) - their prompts run here, through your security gate. Otherwise guests are view-only.",
            ),
        ];
        ui.add_enabled_ui(idle, |ui| check(ui, &mut share.allow_edit, &words));
    });
    // Above Start: what a driving guest may do is read before the share is live.
    if share.allow_edit {
        share.guest_auto.ui(ui, ctx);
        ui.add_space(6.0);
    }
    let start = Button::new("Start sharing")
        .kind(ButtonKind::Ok)
        .icon("shareLive");
    match foot(ui, &[(change, idle), (start, idle && share.is_told())]) {
        Some(0) => share.form.changing = true,
        Some(_) => share.start(ctx),
        None => {}
    }
    if share.busy == Some(Busy::Starting) {
        let to = format!("Connecting to {} and minting your invite", relay.label);
        progress(ui, "Opening the room\u{2026}", &to);
    }
    hint(
        ui,
        "Starting a share opens an end-to-end-encrypted room and broadcasts this session live. You can stop any time.",
    );
}

/// `.share-prog`: what a start is doing. Its dot stands still.
fn progress(ui: &mut Ui, what: &str, how: &str) {
    let l = look(ui.ctx());
    let out = Frame::new()
        .fill(mix(l.accent_2, 0.08, l.bg_2))
        .stroke(Stroke::new(1.0, mix(l.accent_2, 0.3, l.line)))
        .corner_radius(9)
        .inner_margin(Margin {
            left: 28,
            right: 11,
            top: 9,
            bottom: 9,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            text(ui, SMALL.line(1.45), l.txt, &[Part::Strong(what)]);
            text(ui, LABEL.line(1.45), l.txt_3, &[Part::Plain(how)]);
        });
    let at = out.response.rect.min + vec2(15.0, 18.0);
    ui.painter().circle_filled(at, 4.0, l.accent_2);
    ui.add_space(8.0);
}

fn live(ui: &mut Ui, sections: &mut Sections<'_>, ctx: &AreaCtx<'_>, share: &mut Share) {
    let edit = share.drives();
    let Some(status) = &share.status else {
        return;
    };
    if share.unread.is_some() {
        caution(
            ui,
            "Couldn't reach the engine; the share may still be live.",
        );
        ui.add_space(6.0);
    }
    live_head(ui, status, edit);
    let view = (
        status.browser_view_link.as_deref().unwrap_or_default(),
        status.view_link.as_deref().unwrap_or_default(),
    );
    if edit {
        let drive = (
            status.browser_link.as_deref().unwrap_or_default(),
            status.full_link.as_deref().unwrap_or_default(),
        );
        let words = InviteWords {
            id: "sec-invite",
            title: "Edit invite link",
            label: "Edit invite link (guest can drive)",
            hint: "Send this to someone who should DRIVE this session - every prompt still runs here, through your security gate. The room key rides the link end-to-end; the relay never reads it.",
        };
        invite(ui, sections, ctx, &words, drive);
        let words = InviteWords {
            id: "sec-invite-view",
            title: "View-only invite link",
            label: "View-only invite link (watch only)",
            hint: "Send this to someone who should only WATCH. Same room, same end-to-end key path - but no write token, so this link can never drive. Stop + reshare to rotate.",
        };
        invite(ui, sections, ctx, &words, view);
    } else {
        // Never `browser_link` or `full_link`: they are the ones that drive.
        let words = InviteWords {
            id: "sec-invite",
            title: "Invite link + QR",
            label: "View-only invite link",
            hint: "Send this to someone running LUCID. It carries the room key end-to-end - the relay can never read the session. Anyone with the link can watch; stop + reshare to rotate.",
        };
        invite(ui, sections, ctx, &words, view);
    }
    if edit {
        sections.show(ui, "sec-guest-auto", "Full auto", First::Open, |ui| {
            share.guest_auto.ui(ui, ctx);
        });
    }
    sections.show(ui, "sec-participants", "Participants", First::Open, |ui| {
        roster(ui, &status.participants);
    });
}

/// `.share-live-head`.
#[expect(clippy::fn_params_excessive_bools, reason = "whether guests may drive")]
fn live_head(ui: &mut Ui, status: &CollabShareStatus, edit: bool) {
    let relay = status
        .relay_label
        .as_deref()
        .unwrap_or_else(|| source_words(status.relay_source.as_deref().unwrap_or_default()).0);
    let l = look(ui.ctx());
    ui.add_space(2.0);
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 21.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (dot, _) = ui.allocate_exact_size(vec2(9.0, 20.0), Sense::hover());
            live_dot(ui, dot.center(), 9.0, true);
            let words = format!("Live \u{b7} {relay}");
            let room = ui.available_width() - if edit { 84.0 } else { 0.0 };
            ui.scope(|ui| {
                ui.set_max_width(room);
                ROW.weight(600.0).line_label(ui, &words, l.txt);
            });
            if edit {
                dock::tag(ui, "can edit", Tag::Edit);
            }
        },
    );
    ui.add_space(8.0);
}

struct InviteWords {
    id: &'static str,
    title: &'static str,
    label: &'static str,
    hint: &'static str,
}

/// One invite: the phone link with its QR code, and the desktop link under it.
fn invite(
    ui: &mut Ui,
    sections: &mut Sections<'_>,
    ctx: &AreaCtx<'_>,
    words: &InviteWords,
    (browser, desktop): (&str, &str),
) {
    let Invite { phone, desktop } = links::classify(browser, desktop);
    sections.show(ui, words.id, words.title, First::Open, |ui| {
        match &phone {
            Some(phone) => {
                let send = format!("{} \u{b7} send this to a phone or browser", words.label);
                icon_label(ui, "phone", look(ui.ctx()).accent_2, &send);
                link_row(
                    ui,
                    ctx,
                    phone.url,
                    &Copy {
                        action: "Copy phone link",
                        icon: "phone",
                        kind: ButtonKind::Ok,
                        what: &format!("{} \u{b7} phone link", words.title),
                        then: "Text or AirDrop it to your phone - it opens in a browser.",
                    },
                );
                if phone.lan_only {
                    caution(
                        ui,
                        "This is a local-network address, so it opens only on a phone on the same Wi-Fi / VPN.",
                    );
                }
            }
            None => caution(
                ui,
                "No phone link yet - this room only has a desktop link.",
            ),
        }
        if let Some(url) = desktop {
            ui.add_space(4.0);
            icon_label(
                ui,
                "link",
                look(ui.ctx()).txt_4,
                "Desktop only \u{b7} paste into another LUCID, don't open on a phone",
            );
            link_row(
                ui,
                ctx,
                url,
                &Copy {
                    action: "Copy desktop link",
                    icon: "link",
                    kind: ButtonKind::Default,
                    what: &format!("{} \u{b7} desktop link", words.title),
                    then: "Paste into another LUCID desktop. Don't open it on a phone.",
                },
            );
        }
        hint(ui, words.hint);
        if let Some(phone) = &phone {
            let caption = if phone.lan_only {
                "Scan with a phone on the same Wi-Fi / VPN"
            } else {
                "Scan with your phone camera"
            };
            qr(ui, phone.url, caption);
        }
    });
}

/// The quiet zone around a QR code, in modules (`qrSvg`'s `margin: 2`).
const QR_MARGIN: usize = 2;
/// `.share-qr svg` and the white card's padding.
const QR_SIZE: f32 = 200.0;
const QR_PAD: f32 = 12.0;

/// Paints `url` as a QR code, black on white whatever the theme. Nothing when it does not fit a
/// code.
fn qr(ui: &mut Ui, url: &str, caption: &str) {
    // Encoding is not free and the link does not change: once per link.
    let key = Id::unique("lucid-share-qr").with(url);
    let mesh = ui
        .data(|d| d.get_temp::<Option<std::sync::Arc<Vec<Vec<bool>>>>>(key))
        .unwrap_or_else(|| {
            let code = encode_qr(url).ok().map(|c| std::sync::Arc::new(c.modules));
            ui.data_mut(|d| d.insert_temp(key, code.clone()));
            code
        });
    let Some(modules) = mesh else {
        return;
    };
    let count = |n: usize| u16::try_from(n).map_or(1.0, f32::from);
    // Whole physical pixels per module, so no seams appear between them.
    let scale = ui.pixels_per_point();
    let cells = count(modules.len() + 2 * QR_MARGIN);
    let module = (QR_SIZE / cells * scale).floor().max(1.0) / scale;
    let side = module * cells + 2.0 * QR_PAD;
    ui.add_space(12.0);
    let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), side), Sense::hover());
    let left = ((row.center().x - side / 2.0) * scale).round() / scale;
    let card = Rect::from_min_size(pos2(left, row.top()), Vec2::splat(side));
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, "QR code of the phone link"));
    if ui.is_rect_visible(card) {
        let painter = ui.painter();
        painter.rect_filled(card, 10.0, Color32::WHITE);
        let zero = card.min + Vec2::splat(QR_PAD);
        for (row, line) in modules.iter().enumerate() {
            for (column, dark) in line.iter().enumerate() {
                if *dark {
                    let at = vec2(count(column + QR_MARGIN), count(row + QR_MARGIN)) * module;
                    painter.rect_filled(
                        Rect::from_min_size(zero + at, Vec2::splat(module)),
                        CornerRadius::ZERO,
                        Color32::BLACK,
                    );
                }
            }
        }
    }
    ui.add_space(6.0);
    let l = look(ui.ctx());
    let g = LABEL.one_line(ui.ctx(), caption, l.txt_3, ui.available_width() - 18.0);
    let (row, r) = ui.allocate_exact_size(vec2(ui.available_width(), g.size().y), Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, caption));
    let left = row.center().x - f32::midpoint(g.size().x, 18.0);
    let icon = Rect::from_center_size(pos2(left + 6.0, row.center().y), Vec2::splat(12.0));
    paint_icon(ui.painter(), icon, "phone", l.accent_2);
    ui.painter()
        .galley(pos2(left + 18.0, row.top()), g, l.txt_3);
}

/// A copy button and what it says afterwards.
struct Copy<'a> {
    action: &'a str,
    icon: &'a str,
    kind: ButtonKind,
    what: &'a str,
    then: &'a str,
}

/// `.share-linkrow`: the link in its box, cut to the room, and the button that copies all of it.
fn link_row(ui: &mut Ui, ctx: &AreaCtx<'_>, url: &str, copy: &Copy<'_>) {
    let l = look(ui.ctx());
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 34.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            let button = Button::new(copy.action).icon(copy.icon).kind(copy.kind);
            if ui.add(button).clicked() {
                ui.ctx().copy_text(url.to_owned());
                // egui cannot report a refused clipboard, so there is no failure toast.
                ctx.toast(
                    ToastOpts::new(format!("{} copied", copy.what), copy.then).timeout(1800.0),
                );
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let desktop = copy.kind == ButtonKind::Default;
                let (fill, ink) = if desktop {
                    (l.bg_1, l.txt_3)
                } else {
                    (l.bg_0, l.txt)
                };
                Frame::new()
                    .fill(fill)
                    .stroke(Stroke::new(1.0, l.line_strong))
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let job = paragraph(
                            ui,
                            SMALL.line(1.4).spacing(0.0).mono(),
                            ink,
                            &[Part::Plain(url)],
                        );
                        ui.add(Label::new(job).truncate());
                    });
            });
        },
    );
}

/// A guest as shown: the name is the guest's own text, plain and on one line (`participantSummary`).
fn guest(person: &CollabParticipant) -> (&str, Tag) {
    let access = person.extra.get("access").and_then(|a| a.as_str());
    let tag = if access == Some("edit") {
        Tag::Edit
    } else {
        Tag::Plain
    };
    let name = person.name.trim();
    (if name.is_empty() { "guest" } else { name }, tag)
}

fn access(tag: Tag) -> &'static str {
    if tag == Tag::Edit { "edit" } else { "view" }
}

/// A dot, the name, and the access tag at the right.
fn person_row(ui: &mut Ui, person: &CollabParticipant, dot: Color32) {
    let l = look(ui.ctx());
    let (name, tag) = guest(person);
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 20.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            dock::tag(ui, access(tag), tag);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let (at, _) = ui.allocate_exact_size(vec2(7.0, 20.0), Sense::hover());
                ui.painter().circle_filled(at.center(), 3.5, dot);
                NOTE.line_label(ui, name, l.txt);
            });
        },
    );
}

fn nobody(ui: &mut Ui, words: &str) {
    let l = look(ui.ctx());
    ui.add_space(6.0);
    iconed(ui, "clock", l.txt_4, SMALL, &[Part::Plain(words)]);
    ui.add_space(6.0);
}

/// `.share-peers`.
fn roster(ui: &mut Ui, people: &[CollabParticipant]) {
    let l = look(ui.ctx());
    if people.is_empty() {
        nobody(ui, "Waiting for someone to join\u{2026}");
        return;
    }
    ScrollArea::vertical()
        .id_salt("share-peers")
        .max_height(140.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            for person in people {
                Frame::new()
                    .fill(l.bg_1)
                    .corner_radius(7)
                    .inner_margin(Margin::symmetric(9, 6))
                    .show(ui, |ui| person_row(ui, person, l.cyan));
            }
        });
}

/// `.share-dock-people`: who is here, under the head.
fn people(ui: &mut Ui, dock: Rect, people: &[CollabParticipant]) {
    let l = look(ui.ctx());
    let width = dock.width() - 16.0;
    let at = Rect::from_min_size(dock.min + vec2(8.0, 42.0), vec2(width, 200.0));
    ui.scope_builder(UiBuilder::new().max_rect(at), |ui| {
        let shadow = egui::Shadow {
            offset: [0, 12],
            blur: 28,
            spread: 0,
            color: alpha(l.sh, 0.5),
        };
        let frame = Frame::new()
            .fill(l.bg_0)
            .stroke(Stroke::new(1.0, l.line))
            .corner_radius(9)
            .shadow(shadow)
            .inner_margin(6);
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            if people.is_empty() {
                nobody(ui, "No one connected yet");
            }
            ScrollArea::vertical()
                .id_salt("share-people")
                .max_height(186.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for person in people {
                        let edit = guest(person).1 == Tag::Edit;
                        person_row(ui, person, if edit { l.green } else { l.cyan });
                    }
                });
        });
    });
}

/// The chip beside a relay's name (`relaySourceTag`).
fn source_words(source: &str) -> (&'static str, Tag) {
    match source {
        "lucid" => ("TechLead 187 LLC relay", Tag::Accent),
        "public" => ("public relay", Tag::Plain),
        "embedded" => ("no third party", Tag::Plain),
        _ => ("self-hosted relay", Tag::Plain),
    }
}

fn source_tag(ui: &mut Ui, source: &str) {
    let (words, tag) = source_words(source);
    dock::tag(ui, words, tag);
}
